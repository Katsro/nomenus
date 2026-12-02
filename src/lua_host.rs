//! Lua 宿主：脚本只能看见一张白名单里的接口。
//!
//! 三条边界：
//! - 加载期可以注册资源、可以循环；**帧循环内绝不调用 Lua**
//! - 脚本返回数据，不直接改世界：Rust 是世界的唯一所有者
//! - 每次执行有指令预算，超了当场中止（`BUDGET`），避免脚本把一帧拖住
//!
//! 沙箱做法：`_ENV` 是一个空表，`__index` 指向白名单，`__newindex` 直接报错 ——
//! 脚本读得到该读的，写不出任何全局。

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use mlua::{HookTriggers, Lua, Table, Value, VmState};

/// 一次脚本执行的时间预算。
const BUDGET: Duration = Duration::from_millis(50);
/// 每多少条指令检查一次预算。
const HOOK_EVERY: u32 = 10_000;

#[derive(Clone, Debug, PartialEq)]
pub struct TileDef {
    pub id: String,
    pub solid: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LightDef {
    pub id: String,
    pub radius: f32,
    pub rgb: [f32; 3],
}

#[derive(Default)]
struct Sink {
    out: String,
    /// 地形生成规则，由 `nomenus.terrain{expr=...}` 编译进来
    terrain: Option<crate::eval::Program>,
    tiles: Vec<TileDef>,
    lights: Vec<LightDef>,
    cfg: HashMap<String, u32>,
}

pub struct Host {
    lua: Lua,
    env: Table,
    sink: Rc<RefCell<Sink>>,
}

impl Host {
    pub fn new() -> Result<Self, String> {
        let lua = Lua::new();
        let sink = Rc::new(RefCell::new(Sink::default()));

        let api = lua.create_table().map_err(err)?;
        build_api(&lua, &api, &sink)?;
        let env = build_env(&lua, &api)?;

        Ok(Self { lua, env, sink })
    }

    /// 跑一段 Lua。返回脚本通过 `nomenus.log` 写出的文本。
    pub fn run(&mut self, src: &str) -> Result<String, String> {
        self.sink.borrow_mut().out.clear();

        let deadline = Instant::now() + BUDGET;
        self.lua
            .set_hook(
                HookTriggers::new().every_nth_instruction(HOOK_EVERY),
                move |_lua, _dbg| {
                    if Instant::now() > deadline {
                        Err(mlua::Error::RuntimeError(
                            "script budget exceeded (50 ms)".into(),
                        ))
                    } else {
                        Ok(VmState::Continue)
                    }
                },
            )
            .map_err(err)?;

        let chunk = self
            .lua
            .load(src)
            .set_name("=cmd")
            .set_environment(self.env.clone());
        let result = chunk.exec();
        self.lua.remove_hook();

        match result {
            Ok(()) => Ok(self.sink.borrow().out.clone()),
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn tiles(&self) -> Vec<TileDef> {
        self.sink.borrow().tiles.clone()
    }

    pub fn lights(&self) -> Vec<LightDef> {
        self.sink.borrow().lights.clone()
    }

    pub fn cfg(&self, key: &str) -> Option<u32> {
        self.sink.borrow().cfg.get(key).copied()
    }

    pub fn terrain(&self) -> Option<crate::eval::Program> {
        self.sink.borrow().terrain.clone()
    }
}

/// Lua 的整数与浮点是两个类型，取值时都要认。
fn as_f32(v: &Value) -> Option<f32> {
    match v {
        Value::Number(n) => Some(*n as f32),
        Value::Integer(i) => Some(*i as f32),
        _ => None,
    }
}

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// 白名单：只有这些名字在脚本里可见。
fn build_env(lua: &Lua, api: &Table) -> Result<Table, String> {
    let allowed = lua.create_table().map_err(err)?;

    for name in ["math", "string", "table"] {
        let lib: Value = lua.globals().get(name).map_err(err)?;
        allowed.set(name, lib).map_err(err)?;
    }
    for name in ["type", "tonumber", "tostring", "ipairs", "pairs", "select", "error", "assert"] {
        let f: Value = lua.globals().get(name).map_err(err)?;
        allowed.set(name, f).map_err(err)?;
    }
    allowed.set("nomenus", api.clone()).map_err(err)?;

    let env = lua.create_table().map_err(err)?;
    let meta = lua.create_table().map_err(err)?;
    meta.set("__index", allowed).map_err(err)?;
    // 写全局一律报错：脚本不该有地方存状态
    meta.set(
        "__newindex",
        lua.create_function(|_, (_t, k, _v): (Table, Value, Value)| {
            let name = match &k {
                Value::String(s) => s.to_string_lossy(),
                other => format!("{other:?}"),
            };
            Err::<(), _>(mlua::Error::RuntimeError(format!(
                "cannot assign global {name}: scripts must not keep state"
            )))
        })
        .map_err(err)?,
    )
    .map_err(err)?;
    env.set_metatable(Some(meta)).map_err(err)?;

    Ok(env)
}

fn build_api(lua: &Lua, api: &Table, sink: &Rc<RefCell<Sink>>) -> Result<(), String> {
    {
        let sink = sink.clone();
        api.set(
            "log",
            lua.create_function(move |_, msg: String| {
                let mut s = sink.borrow_mut();
                s.out.push_str(&msg);
                s.out.push('\n');
                Ok(())
            })
            .map_err(err)?,
        )
        .map_err(err)?;
    }

    {
        let sink = sink.clone();
        api.set(
            "cfg",
            lua.create_function(move |_, (key, value): (String, Option<u32>)| {
                let mut s = sink.borrow_mut();
                match value {
                    Some(v) => {
                        s.cfg.insert(key, v);
                        Ok(Value::Nil)
                    }
                    None => Ok(match s.cfg.get(&key) {
                        Some(v) => Value::Integer(*v as i64),
                        None => Value::Nil,
                    }),
                }
            })
            .map_err(err)?,
        )
        .map_err(err)?;
    }

    {
        let sink = sink.clone();
        api.set(
            "tile",
            lua.create_function(move |_, t: Table| {
                let id: String = t.get("id").map_err(|_| {
                    mlua::Error::RuntimeError("tile: field 'id' must be a string".into())
                })?;
                let solid: bool = t.get("solid").unwrap_or(false);
                let mut s = sink.borrow_mut();
                if s.tiles.iter().any(|x| x.id == id) {
                    return Err(mlua::Error::RuntimeError(format!(
                        "tile: duplicate id {id:?}"
                    )));
                }
                s.tiles.push(TileDef { id, solid });
                Ok(())
            })
            .map_err(err)?,
        )
        .map_err(err)?;
    }

    {
        let sink = sink.clone();
        api.set(
            "light",
            lua.create_function(move |_, t: Table| {
                let id: String = t.get("id").map_err(|_| {
                    mlua::Error::RuntimeError("light: field 'id' must be a string".into())
                })?;
                let radius = match t.get::<Value>("radius").ok().as_ref().and_then(as_f32) {
                    Some(n) => n,
                    None => {
                        return Err(mlua::Error::RuntimeError(format!(
                            "light {id:?}: field 'radius' must be a number"
                        )))
                    }
                };
                if !(radius.is_finite() && radius > 0.0) {
                    return Err(mlua::Error::RuntimeError(format!(
                        "light {id:?}: radius must be positive, got {radius}"
                    )));
                }
                let rgb: Table = t.get("rgb").map_err(|_| {
                    mlua::Error::RuntimeError(format!(
                        "light {id:?}: field 'rgb' must be a table of 3 numbers"
                    ))
                })?;
                let mut c = [0.0f32; 3];
                for (i, item) in c.iter_mut().enumerate() {
                    *item = match rgb.get::<Value>(i + 1).ok().as_ref().and_then(as_f32) {
                        Some(n) => n,
                        None => {
                            return Err(mlua::Error::RuntimeError(format!(
                                "light {id:?}: rgb needs 3 numbers"
                            )))
                        }
                    };
                }
                let mut s = sink.borrow_mut();
                if s.lights.iter().any(|x| x.id == id) {
                    return Err(mlua::Error::RuntimeError(format!(
                        "light: duplicate id {id:?}"
                    )));
                }
                s.lights.push(LightDef { id, radius, rgb: c });
                Ok(())
            })
            .map_err(err)?,
        )
        .map_err(err)?;
    }

    {
        // 立即求值：给调试通道用，也方便验证表达式
        api.set(
            "eval",
            lua.create_function(|_, (src, vars): (String, Option<Table>)| {
                let prog = crate::eval::Program::compile(&src)
                    .map_err(|e| mlua::Error::RuntimeError(format!("eval: {e}")))?;
                let mut vals = vec![0i32; prog.names.len()];
                if let Some(t) = vars {
                    for (i, n) in prog.names.iter().enumerate() {
                        if let Ok(v) = t.get::<i32>(n.as_str()) {
                            vals[i] = v;
                        }
                    }
                }
                prog.run(&vals)
                    .map_err(|e| mlua::Error::RuntimeError(format!("eval: {e}")))
            })
            .map_err(err)?,
        )
        .map_err(err)?;
    }

    {
        // 注册地形规则：表达式只编译一次，之后 GPU/CPU 都跑同一份程序
        let sink = sink.clone();
        api.set(
            "terrain",
            lua.create_function(move |_, t: Table| {
                let src: String = t.get("expr").map_err(|_| {
                    mlua::Error::RuntimeError("terrain: field 'expr' must be a string".into())
                })?;
                let prog = crate::eval::Program::compile(&src)
                    .map_err(|e| mlua::Error::RuntimeError(format!("terrain: {e}")))?;
                sink.borrow_mut().terrain = Some(prog.clone());
                // 渲染线程下一帧取走，重算并重画
                crate::set_terrain(prog);
                Ok(())
            })
            .map_err(err)?,
        )
        .map_err(err)?;
    }

    {
        api.set(
            "rot",
            lua.create_function(|_, mode: i32| {
                let m = mode.rem_euclid(4);
                crate::set_rot(m);
                Ok(m)
            })
            .map_err(err)?,
        )
        .map_err(err)?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host() -> Host {
        Host::new().unwrap()
    }

    #[test]
    fn logs_text() {
        let mut h = host();
        assert_eq!(h.run(r#"nomenus.log("hi")"#).unwrap(), "hi\n");
    }

    #[test]
    fn registers_tiles_and_lights() {
        let mut h = host();
        h.run(
            r#"
            for i = 1, 3 do
              nomenus.tile{ id = "t" .. i, solid = i > 1 }
            end
            nomenus.light{ id = "lamp", radius = 6, rgb = {1, 0.8, 0.3} }
            "#,
        )
        .unwrap();
        let tiles = h.tiles();
        assert_eq!(tiles.len(), 3);
        assert!(tiles[2].solid);
        let lights = h.lights();
        assert_eq!(lights[0].radius, 6.0);
        assert_eq!(lights[0].rgb[1], 0.8);
    }

    #[test]
    fn rejects_writing_globals() {
        let mut h = host();
        let e = h.run("x = 1").unwrap_err();
        assert!(e.contains("must not keep state"), "{e}");
    }

    #[test]
    fn hides_dangerous_libraries() {
        let mut h = host();
        for name in ["io", "os", "require", "dofile", "load", "debug", "package"] {
            let src = format!(r#"nomenus.log(type({name}))"#);
            let out = h.run(&src).unwrap();
            assert_eq!(out.trim(), "nil", "{name} should be hidden");
        }
    }

    #[test]
    fn budget_stops_runaway_loop() {
        let mut h = host();
        let e = h.run("while true do end").unwrap_err();
        assert!(e.contains("budget"), "{e}");
    }

    #[test]
    fn reports_bad_field() {
        let mut h = host();
        let e = h
            .run(r#"nomenus.light{ id = "x", radius = "6", rgb = {1,1,1} }"#)
            .unwrap_err();
        assert!(e.contains("radius"), "{e}");
    }
}
