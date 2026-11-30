//! The `core.scripting` plugin: provides the `script.runtime` service from
//! the composition root's chosen [`ScriptRuntime`] implementation and drives
//! it once per FixedUpdate. World replacements are detected through the
//! engine's world generation (which changes only when the whole world is
//! swapped), so stale per-entity host state cannot leak into a new world
//! while ordinary command-driven revision changes never disturb running
//! scripts; unregistering the plugin drops the runtime and with it every
//! script host.

use moni_core::engine::{ScriptRuntime, ScriptTickOutput};
use moni_core::host::{
    Plugin, PluginContext, PluginError, PluginOutput, SCRIPT_RUNTIME_SERVICE, SystemDescriptor,
    SystemStage,
};

pub struct ScriptingPlugin {
    /// World generation seen by the last tick; a change means the world was
    /// replaced (load or reset) and every host must be dropped.
    seen_generation: Option<u64>,
}

impl ScriptingPlugin {
    pub fn new() -> Self {
        Self {
            seen_generation: None,
        }
    }
}

impl Default for ScriptingPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for ScriptingPlugin {
    fn id(&self) -> &'static str {
        "core.scripting"
    }

    /// Publishes the TypeScript compiler during the registration phase when
    /// the `compile` feature is enabled, so frontends (the editor, `moni
    /// run`) can compile project scripts without knowing which crate
    /// implements them. The shipped player omits the feature and with it the
    /// swc compiler.
    fn register(
        &mut self,
        registry: &mut moni_core::host::PluginRegistry,
    ) -> Result<(), PluginError> {
        #[cfg(feature = "compile")]
        registry.register_service(
            moni_core::scripting::SCRIPT_COMPILER_SERVICE,
            std::sync::Arc::new(crate::compile::SwcTypeScriptCompiler)
                as std::sync::Arc<dyn moni_core::scripting::TypeScriptCompiler>,
        )?;
        #[cfg(not(feature = "compile"))]
        let _ = registry;
        Ok(())
    }

    fn systems(&self) -> Vec<SystemDescriptor> {
        vec![SystemDescriptor {
            id: "core.scripting.fixed_update",
            plugin_id: "core.scripting",
            stage: SystemStage::FixedUpdate,
            affinity: moni_core::host::ThreadAffinity::Logic,
            after: vec![],
            access: vec![
                moni_core::host::Access::write(moni_core::host::Resource::World),
                moni_core::host::Access::write(moni_core::host::Resource::Scripts),
            ],
        }]
    }

    fn start(&mut self, context: &mut PluginContext) -> Result<(), PluginError> {
        context.require("script.execute")?;
        context.provide_service(
            SCRIPT_RUNTIME_SERVICE,
            Box::new(crate::QuickJsScriptRuntime::new()) as Box<dyn ScriptRuntime>,
        )?;
        self.seen_generation = Some(context.world_generation());
        Ok(())
    }

    fn stop(&mut self, _context: &mut PluginContext) {
        // Dropping the service (unregister removes the provider entry)
        // releases every script host; nothing to do explicitly here.
    }

    fn execute(
        &mut self,
        stage: SystemStage,
        context: &mut PluginContext,
    ) -> Result<PluginOutput, PluginError> {
        if stage != SystemStage::FixedUpdate {
            return Ok(PluginOutput::None);
        }
        context.require("script.execute")?;
        let generation = context.world_generation();
        if self.seen_generation != Some(generation) {
            self.seen_generation = Some(generation);
            context.clear_script_runtime()?;
        }
        let (tick, dt) = {
            let world = context.world()?;
            (world.tick, 1.0 / f64::from(world.tick_rate))
        };
        let ScriptTickOutput { commands, events } = context.tick_script_runtime(tick, dt)?;
        context.absorb_script_events(events);
        for (origin, command) in commands {
            context.apply_script_command(origin, command);
        }
        Ok(PluginOutput::None)
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moni_core::engine::{Command, Engine, EntitySpec, Event, ScriptSpec};
    use moni_core::session::RuntimeSession;

    /// Top-level state that must survive every tick, even though each tick
    /// also mutates the world (and therefore the revision) through a command.
    const COUNTER: &str = r#"
let count = 0;
function onTick(ctx, dt) {
  count += 1;
  ctx.log("count-" + count);
  ctx.setTransform({ x: count, y: 0, rotation: 0 });
}
"#;

    fn counter_session() -> RuntimeSession {
        // These tests load no files; the session still gets a real directory
        // source over the crate directory (the test binary's working one).
        let source: moni_core::content::SharedContent = std::sync::Arc::new(
            moni_core::content::DirectoryContentSource::new(
                std::env::current_dir().expect("cwd"),
                true,
            )
            .expect("open the crate directory"),
        );
        let mut session = RuntimeSession::new(
            Engine::new(),
            moni_core::profile::Profile::named("minimal").expect("the minimal profile exists"),
            source.clone(),
            source,
        );
        session
            .apply(Command::Spawn {
                spec: EntitySpec {
                    name: Some("counter".to_string()),
                    script: Some(ScriptSpec {
                        source: COUNTER.to_string(),
                    }),
                    ..Default::default()
                },
            })
            .expect("spawn the scripted entity");
        session
            .host_mut()
            .register_plugin(
                Box::new(ScriptingPlugin::new()),
                &["script.execute".to_string()],
            )
            .expect("register the scripting plugin");
        session
            .host_mut()
            .start_plugin("core.scripting")
            .expect("start scripting");
        session
    }

    fn script_logs(session: &mut RuntimeSession) -> Vec<String> {
        session
            .host_mut()
            .take_events()
            .into_iter()
            .filter_map(|event| match event {
                Event::ScriptLog { message, .. } => Some(message),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn script_state_survives_ticks_whose_commands_change_the_revision() {
        let mut session = counter_session();
        for tick in 1..=3 {
            session
                .host_mut()
                .run_stage(SystemStage::FixedUpdate)
                .expect("run one fixed update");
            assert_eq!(
                script_logs(&mut session),
                vec![format!("count-{tick}")],
                "tick {tick} continues the script's top-level state"
            );
        }
    }

    #[test]
    fn replacing_the_world_restarts_every_script() {
        let mut session = counter_session();
        session
            .host_mut()
            .run_stage(SystemStage::FixedUpdate)
            .expect("first tick");
        assert_eq!(script_logs(&mut session), vec!["count-1".to_string()]);
        session.engine_mut().reset();
        session
            .apply(Command::Spawn {
                spec: EntitySpec {
                    script: Some(ScriptSpec {
                        source: COUNTER.to_string(),
                    }),
                    ..Default::default()
                },
            })
            .expect("spawn again in the new world");
        session
            .host_mut()
            .run_stage(SystemStage::FixedUpdate)
            .expect("tick in the new world");
        assert_eq!(
            script_logs(&mut session),
            vec!["count-1".to_string()],
            "a replaced world starts the script from scratch"
        );
    }
}
