//! Wasmtime host that runs Supremacy bots as engine brains.
//!
//! # Bot ABI
//!
//! A bot is a WebAssembly module with no WASI. It imports functions from the
//! `sup` module (see [`ABI_IMPORTS`] and `docs/bot-abi.md`) and exports:
//!
//! | Export | Signature | Required |
//! | --- | --- | --- |
//! | `memory` | memory | yes |
//! | `sup_tick` | `() -> ()` | yes |
//! | `sup_init` | `(kind: i32, id: i32, team_size: i32) -> ()` | no |
//! | `sup_on_message` | `(from: i32, len: i32) -> ()` | no |
//! | `sup_msg_buf` | `() -> i32`, address of a 64-byte buffer | with `sup_on_message` |
//!
//! Every unit runs its own instance. Each tick a unit gets [`TICK_FUEL`] units
//! of fuel (about one per WASM instruction) shared by `sup_on_message` and
//! `sup_tick`. Running out ends the unit's turn for that tick without error;
//! anything else that traps disables the unit for a while and restarts it.

pub mod team;

use std::sync::Arc;
use supremacy_engine::world::{Brain, Fault, RadioError, UnitApi};
pub use team::Team;
use wasmtime::{
    Caller, Config, Engine, Extern, Instance, Linker, Memory, Module, Store, StoreLimits,
    StoreLimitsBuilder, Trap, TypedFunc,
};

/// Fuel per unit per tick.
pub const TICK_FUEL: u64 = 50_000;
/// Fuel for `sup_init`, which may need to set up tables.
pub const INIT_FUEL: u64 = 1_000_000;
/// Linear memory cap per unit.
pub const MEMORY_LIMIT: usize = 16 << 20;
/// Fuel charged for every host call, on top of the instructions.
const HOST_CALL_FUEL: u64 = 20;
/// Extra fuel charged for a scan.
const SCAN_FUEL: u64 = 500;
/// Bytes per contact written by `scan`.
pub const CONTACT_SIZE: usize = 16;

/// Names of the functions a bot may import from module `sup`.
pub const ABI_IMPORTS: &[&str] = &[
    "me_id",
    "me_kind",
    "me_x",
    "me_y",
    "me_heading",
    "me_speed",
    "me_hp",
    "me_reload",
    "tick",
    "arena_w",
    "arena_h",
    "team_size",
    "team_member",
    "drive",
    "aim",
    "fire",
    "scan",
    "send",
    "broadcast",
    "log",
    "rand",
    "wall_count",
    "wall",
    "fuel_left",
    "lob",
];

/// Creates a Wasmtime engine configured for deterministic, metered bots.
pub fn engine() -> anyhow::Result<Engine> {
    let mut c = Config::new();
    c.consume_fuel(true)
        .cranelift_nan_canonicalization(true)
        .relaxed_simd_deterministic(true);
    Ok(Engine::new(&c)?)
}

/// A compiled bot, shared by all units of a team (and across threads).
pub struct BotProgram {
    engine: Engine,
    module: Module,
}

impl BotProgram {
    /// Compiles a bot from WASM bytes (or WAT text, for tests).
    pub fn new(engine: &Engine, bytes: &[u8]) -> anyhow::Result<Arc<BotProgram>> {
        let module = Module::new(engine, bytes)?;
        for import in module.imports() {
            if import.module() != "sup" || !ABI_IMPORTS.contains(&import.name()) {
                anyhow::bail!(
                    "bot imports unknown function {}::{}",
                    import.module(),
                    import.name()
                );
            }
        }
        if module.get_export("sup_tick").is_none() {
            anyhow::bail!("bot does not export sup_tick");
        }
        Ok(Arc::new(BotProgram {
            engine: engine.clone(),
            module,
        }))
    }

    /// Creates a brain for one unit.
    pub fn brain(self: &Arc<Self>) -> anyhow::Result<WasmBrain> {
        WasmBrain::new(self.clone())
    }
}

struct Host {
    /// The engine's API object, valid only while a guest call is running.
    /// Set and cleared by [`WasmBrain::call`].
    api: *mut UnitApi,
    limits: StoreLimits,
}

struct Live {
    store: Store<Host>,
    memory: Memory,
    init: Option<TypedFunc<(i32, i32, i32), ()>>,
    tick: TypedFunc<(), ()>,
    on_message: Option<TypedFunc<(i32, i32), ()>>,
    msg_buf: Option<u32>,
}

/// A unit's brain running a WASM bot.
pub struct WasmBrain {
    program: Arc<BotProgram>,
    live: Live,
}

impl WasmBrain {
    fn new(program: Arc<BotProgram>) -> anyhow::Result<WasmBrain> {
        let live = instantiate(&program)?;
        Ok(WasmBrain { program, live })
    }

    /// Runs a guest call with `api` reachable from host functions. Running out
    /// of fuel is a normal end of turn; any other trap is a fault.
    fn call<R>(
        &mut self,
        api: &mut UnitApi,
        f: impl FnOnce(&mut Store<Host>) -> wasmtime::Result<R>,
    ) -> Result<(), Fault> {
        self.live.store.data_mut().api = api as *mut UnitApi;
        let result = f(&mut self.live.store);
        self.live.store.data_mut().api = std::ptr::null_mut();
        match result {
            Ok(_) => Ok(()),
            Err(e) if e.downcast_ref::<Trap>() == Some(&Trap::OutOfFuel) => {
                api.report_fuel_out();
                Ok(())
            }
            Err(e) => Err(Fault(describe(&e))),
        }
    }
}

fn describe(e: &wasmtime::Error) -> String {
    match e.downcast_ref::<Trap>() {
        Some(t) => format!("trap: {t}"),
        None => format!("{e:#}")
            .lines()
            .next()
            .unwrap_or("error")
            .to_string(),
    }
}

impl Brain for WasmBrain {
    fn begin_tick(&mut self) {
        self.live
            .store
            .set_fuel(TICK_FUEL)
            .expect("fuel is enabled");
    }

    fn init(&mut self, api: &mut UnitApi) -> Result<(), Fault> {
        let Some(init) = self.live.init.clone() else {
            return Ok(());
        };
        let me = api.me();
        let args = (me.kind.code(), me.id as i32, api.team().len() as i32);
        self.live
            .store
            .set_fuel(INIT_FUEL)
            .expect("fuel is enabled");
        let r = self.call(api, |s| init.call(s, args));
        self.live
            .store
            .set_fuel(TICK_FUEL)
            .expect("fuel is enabled");
        r
    }

    fn on_message(&mut self, api: &mut UnitApi, from: u32, data: &[u8]) -> Result<(), Fault> {
        let (Some(f), Some(buf)) = (self.live.on_message.clone(), self.live.msg_buf) else {
            return Ok(());
        };
        if self
            .live
            .memory
            .write(&mut self.live.store, buf as usize, data)
            .is_err()
        {
            return Err(Fault("sup_msg_buf points outside memory".into()));
        }
        self.call(api, |s| f.call(s, (from as i32, data.len() as i32)))
    }

    fn tick(&mut self, api: &mut UnitApi) -> Result<(), Fault> {
        let f = self.live.tick.clone();
        self.call(api, |s| f.call(s, ()))
    }

    fn reset(&mut self) -> Result<(), Fault> {
        self.live =
            instantiate(&self.program).map_err(|e| Fault(format!("restart failed: {e:#}")))?;
        Ok(())
    }
}

fn instantiate(p: &BotProgram) -> anyhow::Result<Live> {
    let host = Host {
        api: std::ptr::null_mut(),
        limits: StoreLimitsBuilder::new()
            .memory_size(MEMORY_LIMIT)
            .instances(1)
            .tables(4)
            .memories(1)
            .build(),
    };
    let mut store = Store::new(&p.engine, host);
    store.limiter(|h| &mut h.limits);
    store.set_fuel(INIT_FUEL)?;
    let instance = linker(&p.engine)?.instantiate(&mut store, &p.module)?;
    let memory = instance
        .get_memory(&mut store, "memory")
        .ok_or_else(|| anyhow::anyhow!("bot does not export memory"))?;
    let tick = instance.get_typed_func::<(), ()>(&mut store, "sup_tick")?;
    let init = optional(&instance, &mut store, "sup_init")?;
    let on_message = optional(&instance, &mut store, "sup_on_message")?;
    let msg_buf = match optional::<(), i32>(&instance, &mut store, "sup_msg_buf")? {
        Some(f) => Some(f.call(&mut store, ())? as u32),
        None => None,
    };
    Ok(Live {
        store,
        memory,
        init,
        tick,
        on_message,
        msg_buf,
    })
}

fn optional<P: wasmtime::WasmParams, R: wasmtime::WasmResults>(
    instance: &Instance,
    store: &mut Store<Host>,
    name: &str,
) -> anyhow::Result<Option<TypedFunc<P, R>>> {
    if instance.get_export(&mut *store, name).is_none() {
        return Ok(None);
    }
    Ok(Some(instance.get_typed_func::<P, R>(store, name)?))
}

/// Charges fuel for a host call and returns the engine API.
fn enter<'a>(caller: &'a mut Caller<'_, Host>, cost: u64) -> wasmtime::Result<&'a mut UnitApi> {
    let fuel = caller.get_fuel()?;
    if fuel < cost {
        caller.set_fuel(0)?;
        return Err(Trap::OutOfFuel.into());
    }
    caller.set_fuel(fuel - cost)?;
    let api = caller.data().api;
    assert!(!api.is_null(), "host function called outside a guest call");
    // SAFETY: `api` was set by `WasmBrain::call` from a live `&mut UnitApi`
    // that outlives the guest call this host function runs inside, and no
    // other reference to it is used until that call returns.
    Ok(unsafe { &mut *api })
}

fn memory(caller: &mut Caller<'_, Host>) -> wasmtime::Result<Memory> {
    match caller.get_export("memory") {
        Some(Extern::Memory(m)) => Ok(m),
        _ => Err(wasmtime::Error::msg("bot does not export memory")),
    }
}

fn read_bytes(caller: &mut Caller<'_, Host>, ptr: i32, len: i32) -> wasmtime::Result<Vec<u8>> {
    let mem = memory(caller)?;
    let mut buf = vec![0u8; len.max(0) as usize];
    mem.read(&*caller, ptr as u32 as usize, &mut buf)
        .map_err(|_| wasmtime::Error::msg("pointer outside memory"))?;
    Ok(buf)
}

fn radio_code(r: Result<(), RadioError>) -> i32 {
    match r {
        Ok(()) => 0,
        Err(RadioError::TooLong) => -1,
        Err(RadioError::QuotaExceeded) => -2,
        Err(RadioError::NoSuchTeammate) => -3,
    }
}

fn linker(engine: &Engine) -> anyhow::Result<Linker<Host>> {
    let mut l = Linker::new(engine);
    macro_rules! getter {
        ($name:literal, |$api:ident| $e:expr) => {
            l.func_wrap(
                "sup",
                $name,
                |mut c: Caller<'_, Host>| -> wasmtime::Result<i32> {
                    let $api = enter(&mut c, HOST_CALL_FUEL)?;
                    Ok($e)
                },
            )?;
        };
    }
    getter!("me_id", |a| a.me().id as i32);
    getter!("me_kind", |a| a.me().kind.code());
    getter!("me_x", |a| a.me().pos.x as i32);
    getter!("me_y", |a| a.me().pos.y as i32);
    getter!("me_heading", |a| a.me().heading);
    getter!("me_speed", |a| a.me().speed as i32);
    getter!("me_hp", |a| a.me().hp);
    getter!("me_reload", |a| a.me().reload as i32);
    getter!("tick", |a| a.tick() as i32);
    getter!("arena_w", |a| a.arena_size().x as i32);
    getter!("arena_h", |a| a.arena_size().y as i32);
    getter!("team_size", |a| a.team().len() as i32);
    getter!("rand", |a| a.rand() as i32);
    getter!("wall_count", |a| a.map().walls.len() as i32);
    l.func_wrap(
        "sup",
        "fuel_left",
        |mut c: Caller<'_, Host>| -> wasmtime::Result<i32> {
            enter(&mut c, HOST_CALL_FUEL)?;
            Ok(c.get_fuel()?.min(i32::MAX as u64) as i32)
        },
    )?;
    l.func_wrap(
        "sup",
        "wall",
        |mut c: Caller<'_, Host>, i: i32, out: i32| -> wasmtime::Result<i32> {
            let Some(w) = enter(&mut c, HOST_CALL_FUEL)?
                .map()
                .walls
                .get(i as usize)
                .copied()
            else {
                return Ok(-1);
            };
            let mut bytes = Vec::with_capacity(16);
            for v in [w.min.x, w.min.y, w.max.x, w.max.y] {
                bytes.extend_from_slice(&(v as i32).to_le_bytes());
            }
            let mem = memory(&mut c)?;
            mem.write(&mut c, out as u32 as usize, &bytes)
                .map_err(|_| wasmtime::Error::msg("wall buffer outside memory"))?;
            Ok(0)
        },
    )?;
    l.func_wrap(
        "sup",
        "team_member",
        |mut c: Caller<'_, Host>, i: i32| -> wasmtime::Result<i32> {
            let a = enter(&mut c, HOST_CALL_FUEL)?;
            Ok(a.team().get(i as usize).map_or(-1, |&id| id as i32))
        },
    )?;
    l.func_wrap(
        "sup",
        "drive",
        |mut c: Caller<'_, Host>, heading: i32, speed: i32| -> wasmtime::Result<()> {
            enter(&mut c, HOST_CALL_FUEL)?.drive(heading, speed as i64);
            Ok(())
        },
    )?;
    l.func_wrap(
        "sup",
        "aim",
        |mut c: Caller<'_, Host>, heading: i32| -> wasmtime::Result<()> {
            enter(&mut c, HOST_CALL_FUEL)?.aim(heading);
            Ok(())
        },
    )?;
    l.func_wrap(
        "sup",
        "fire",
        |mut c: Caller<'_, Host>, range: i32| -> wasmtime::Result<i32> {
            Ok(enter(&mut c, HOST_CALL_FUEL)?.fire(range as i64) as i32)
        },
    )?;
    l.func_wrap(
        "sup",
        "lob",
        |mut c: Caller<'_, Host>, x: i32, y: i32| -> wasmtime::Result<i32> {
            let target = supremacy_engine::Vec2::new(x as i64, y as i64);
            Ok(enter(&mut c, HOST_CALL_FUEL)?.lob(target) as i32)
        },
    )?;
    l.func_wrap(
        "sup",
        "scan",
        |mut c: Caller<'_, Host>,
         heading: i32,
         arc: i32,
         out: i32,
         max: i32|
         -> wasmtime::Result<i32> {
            let contacts = enter(&mut c, HOST_CALL_FUEL + SCAN_FUEL)?.scan(heading, arc);
            let n = contacts.len().min(max.max(0) as usize);
            let mut bytes = Vec::with_capacity(n * CONTACT_SIZE);
            for ct in &contacts[..n] {
                bytes.extend_from_slice(&(ct.id as i32).to_le_bytes());
                bytes.extend_from_slice(&(ct.pos.x as i32).to_le_bytes());
                bytes.extend_from_slice(&(ct.pos.y as i32).to_le_bytes());
                bytes.extend_from_slice(&(ct.heading as i16).to_le_bytes());
                bytes.push(ct.kind.code() as u8);
                bytes.push(ct.enemy as u8);
            }
            let mem = memory(&mut c)?;
            mem.write(&mut c, out as u32 as usize, &bytes)
                .map_err(|_| wasmtime::Error::msg("scan buffer outside memory"))?;
            Ok(contacts.len() as i32)
        },
    )?;
    l.func_wrap(
        "sup",
        "send",
        |mut c: Caller<'_, Host>, to: i32, ptr: i32, len: i32| -> wasmtime::Result<i32> {
            enter(&mut c, HOST_CALL_FUEL)?;
            if len > 1024 {
                return Ok(-1);
            }
            let data = read_bytes(&mut c, ptr, len)?;
            let api = enter(&mut c, 0)?;
            Ok(radio_code(api.send(to as u32, &data)))
        },
    )?;
    l.func_wrap(
        "sup",
        "broadcast",
        |mut c: Caller<'_, Host>, ptr: i32, len: i32| -> wasmtime::Result<i32> {
            enter(&mut c, HOST_CALL_FUEL)?;
            if len > 1024 {
                return Ok(-1);
            }
            let data = read_bytes(&mut c, ptr, len)?;
            let api = enter(&mut c, 0)?;
            Ok(radio_code(api.broadcast(&data)))
        },
    )?;
    l.func_wrap(
        "sup",
        "log",
        |mut c: Caller<'_, Host>, ptr: i32, len: i32| -> wasmtime::Result<()> {
            enter(&mut c, HOST_CALL_FUEL)?;
            let data = read_bytes(&mut c, ptr, len.clamp(0, 256))?;
            enter(&mut c, 0)?.log(&String::from_utf8_lossy(&data));
            Ok(())
        },
    )?;
    Ok(l)
}
