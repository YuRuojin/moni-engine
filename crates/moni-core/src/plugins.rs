use std::any::Any;

use serde_json::Value;

use crate::engine::ScriptRuntime;
use crate::host::{
    Access, CORE_SIMULATION, Plugin, PluginContext, PluginError, PluginOutput, Resource,
    SCRIPT_RUNTIME_SERVICE, SystemDescriptor, SystemStage, ThreadAffinity,
};

/// Core-owned simulation plugin: the switch that lets a session advance
/// logic ticks, plus the fixed tick-rate configuration. Its `LateUpdate`
/// system closes the tick after every `FixedUpdate` system of every plugin
/// ran, so no plugin has to name or order another plugin's system. Stopping
/// it releases every script host through the scripting service.
pub struct SimulationPlugin {
    tick_rate_override: Option<u32>,
}

impl SimulationPlugin {
    pub const ID: &'static str = CORE_SIMULATION;

    pub fn new() -> Self {
        Self {
            tick_rate_override: None,
        }
    }
}

impl Default for SimulationPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for SimulationPlugin {
    fn id(&self) -> &'static str {
        Self::ID
    }

    fn systems(&self) -> Vec<SystemDescriptor> {
        vec![
            SystemDescriptor {
                id: "core.simulation.late_update",
                plugin_id: Self::ID,
                stage: SystemStage::LateUpdate,
                affinity: ThreadAffinity::Logic,
                after: vec![],
                access: vec![Access::write(Resource::World)],
            },
            SystemDescriptor {
                id: "core.simulation.shutdown",
                plugin_id: Self::ID,
                stage: SystemStage::Shutdown,
                affinity: ThreadAffinity::Logic,
                after: vec![],
                access: vec![Access::write(Resource::Scripts)],
            },
        ]
    }

    fn configure(&mut self, config: &Value) -> Result<(), PluginError> {
        let Some(object) = config.as_object() else {
            return Err(PluginError::new("core.simulation config must be an object"));
        };
        for (key, value) in object {
            match key.as_str() {
                "tickRate" => {
                    let rate = value.as_u64().ok_or_else(|| {
                        PluginError::new("core.simulation config 'tickRate' must be an integer")
                    })?;
                    if !(1..=1000).contains(&rate) {
                        return Err(PluginError::new(
                            "core.simulation config 'tickRate' must be between 1 and 1000",
                        ));
                    }
                    self.tick_rate_override = Some(u32::try_from(rate).expect("range checked"));
                }
                other => {
                    return Err(PluginError::new(format!(
                        "core.simulation config has unknown field '{other}'"
                    )));
                }
            }
        }
        Ok(())
    }

    fn start(&mut self, context: &mut PluginContext) -> Result<(), PluginError> {
        context.require("script.execute")?;
        // Simulation consumes the scripting service: starting fails without a
        // registered scripting provider, and the host cascades a removal of
        // the provider to this plugin.
        context.service::<Box<dyn ScriptRuntime>>(SCRIPT_RUNTIME_SERVICE)?;
        if let Some(tick_rate) = self.tick_rate_override {
            context.world_mut()?.tick_rate = tick_rate;
        }
        Ok(())
    }

    fn stop(&mut self, context: &mut PluginContext) {
        if let Err(error) = context.shutdown_scripts() {
            tracing::error!(%error, "core.simulation could not release script hosts on stop");
        }
    }

    fn execute(
        &mut self,
        stage: SystemStage,
        context: &mut PluginContext,
    ) -> Result<PluginOutput, PluginError> {
        match stage {
            SystemStage::LateUpdate => {
                context.require("script.execute")?;
                context.advance_tick()?;
                Ok(PluginOutput::None)
            }
            SystemStage::Shutdown => {
                context.shutdown_scripts()?;
                Ok(PluginOutput::None)
            }
            _ => Ok(PluginOutput::None),
        }
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
