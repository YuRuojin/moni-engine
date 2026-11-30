//! In-crate fixtures for the host, session, and protocol tests: a scripting
//! provider built on a real, minimal [`ScriptRuntime`] that records every
//! tick it is driven for. Tests use it to compose `core.simulation` the way
//! the manifest requires (a registered, started scripting provider) without
//! pulling a JavaScript engine into the core crate.

use std::any::Any;

use crate::engine::{ScriptRuntime, ScriptTickOutput, World};
use crate::host::{
    Access, CORE_SCRIPTING, Plugin, PluginContext, PluginError, PluginOutput, Resource,
    SCRIPT_RUNTIME_SERVICE, SystemDescriptor, SystemStage, ThreadAffinity,
};

/// Records `(tick, dt)` for every call; `clear` empties the record so tests
/// can observe world replacements.
#[derive(Debug, Default)]
pub struct RecordingRuntime {
    pub ticks: Vec<(u64, f64)>,
}

impl ScriptRuntime for RecordingRuntime {
    fn tick(&mut self, _world: &mut World, tick: u64, dt: f64) -> ScriptTickOutput {
        self.ticks.push((tick, dt));
        ScriptTickOutput::default()
    }

    fn host_count(&self) -> usize {
        0
    }

    fn clear(&mut self) {
        self.ticks.clear();
    }
}

/// Provides the `script.runtime` service under the `core.scripting` ID and
/// drives it once per `FixedUpdate`, like the QuickJS provider does.
#[derive(Debug, Default)]
pub struct ScriptingFixturePlugin;

impl Plugin for ScriptingFixturePlugin {
    fn id(&self) -> &'static str {
        CORE_SCRIPTING
    }

    fn systems(&self) -> Vec<SystemDescriptor> {
        vec![SystemDescriptor {
            id: "core.scripting.fixed_update",
            plugin_id: CORE_SCRIPTING,
            stage: SystemStage::FixedUpdate,
            affinity: ThreadAffinity::Logic,
            after: vec![],
            access: vec![
                Access::write(Resource::World),
                Access::write(Resource::Scripts),
            ],
        }]
    }

    fn start(&mut self, context: &mut PluginContext) -> Result<(), PluginError> {
        context.require("script.execute")?;
        context.provide_service(
            SCRIPT_RUNTIME_SERVICE,
            Box::new(RecordingRuntime::default()) as Box<dyn ScriptRuntime>,
        )
    }

    fn stop(&mut self, _context: &mut PluginContext) {}

    fn execute(
        &mut self,
        stage: SystemStage,
        context: &mut PluginContext,
    ) -> Result<PluginOutput, PluginError> {
        if stage != SystemStage::FixedUpdate {
            return Ok(PluginOutput::None);
        }
        context.require("script.execute")?;
        let (tick, dt) = {
            let world = context.world()?;
            (world.tick, 1.0 / f64::from(world.tick_rate))
        };
        context.tick_script_runtime(tick, dt)?;
        Ok(PluginOutput::None)
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// Registers and starts the scripting fixture with the permission the
/// manifest declares.
pub fn start_scripting(host: &mut crate::host::PluginHost) {
    host.register_plugin_with_permissions(
        Box::new(ScriptingFixturePlugin),
        &["script.execute".to_string()],
    )
    .expect("the scripting fixture registers and starts");
}

/// Runs one whole logic tick through the host: `FixedUpdate`, then the
/// `LateUpdate` stage that closes the tick.
pub fn run_tick(host: &mut crate::host::PluginHost) {
    host.run_stage(SystemStage::FixedUpdate)
        .expect("run the fixed update stage");
    host.run_stage(SystemStage::LateUpdate)
        .expect("run the late update stage");
}
