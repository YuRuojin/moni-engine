use std::collections::BTreeMap;

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::components::{ComponentRegistry, ComponentValue, ScriptComponent};
use crate::engine::{
    Entity, EntityId, SNAPSHOT_VERSION, ScriptState, Sprite, Transform, Viewport, World,
};
use crate::scene3d::{Camera3d, Light};

pub const SCENE_FORMAT: &str = "moni-scene";
pub const SCENE_VERSION: u32 = 2;

/// Scene root extension key holding the world-level component version table:
/// dynamic component id -> schema version the scene data was written at.
/// Written by [`save_scene_with_registry`] and consumed by the session's
/// registry-validated load, which rebuilds a live-world table that keeps
/// unregistered and future-version entries (see
/// `session::retain_component_versions`); per-entity component logic must
/// skip this key.
pub const COMPONENT_VERSIONS_KEY: &str = "moni.componentVersions";

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SceneFile {
    format: String,
    version: u32,
    name: String,
    #[serde(default)]
    viewport: Viewport,
    camera: Camera3d,
    #[serde(default)]
    lights: Vec<Light>,
    #[serde(default)]
    extensions: BTreeMap<String, Value>,
    entities: Vec<SceneEntity>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SceneEntity {
    id: EntityId,
    name: String,
    components: BTreeMap<String, Value>,
}

/// Loads a `.mnsc` scene through `source`: reads it, migrates it to the
/// current scene version, validates the structure and core components, and
/// reads referenced script files through the same source. `scene_path` is
/// relative to the source root.
pub fn load_scene_from(
    source: &dyn crate::content::ContentSource,
    scene_path: &str,
) -> anyhow::Result<World> {
    let contents = read_scene_text(source, scene_path)?;
    let scene = parse_scene(&contents, scene_path)?;
    world_from_scene(scene, scene_path, source)
}

/// Validates scene structure without reading external script sources, so
/// tools such as `moni doctor` can inspect a freshly created project before
/// its scripts were compiled. Returns the entity count.
pub fn validate_scene_from(
    source: &dyn crate::content::ContentSource,
    scene_path: &str,
) -> anyhow::Result<usize> {
    let contents = read_scene_text(source, scene_path)?;
    let scene = parse_scene(&contents, scene_path)?;
    let registry = ComponentRegistry::new();
    for entity in &scene.entities {
        if entity.id == 0 {
            bail!("scene entity IDs must be positive in {scene_path}");
        }
        if entity.name.trim().is_empty() {
            bail!("scene entity {} has an empty name", entity.id);
        }
        for (id, raw) in &entity.components {
            if let Some(descriptor) = registry.resolve(id) {
                descriptor
                    .deserialize(raw)
                    .map_err(|error| anyhow::anyhow!("component '{id}': {error}"))?;
            }
        }
    }
    Ok(scene.entities.len())
}

/// Saves the world as a `.mnsc` scene through `source` (atomically).
pub fn save_scene_to(
    source: &dyn crate::content::ContentSource,
    world: &World,
    name: &str,
    scene_path: &str,
) -> anyhow::Result<()> {
    let value = scene_value(world, name)?;
    write_scene_value(source, &value, scene_path)
}

/// Registry-aware save: identical to [`save_scene_to`] except the scene root
/// extensions carry the [`COMPONENT_VERSIONS_KEY`] table (used dynamic
/// component id -> version). The live `world` is never mutated; the table is
/// rebuilt per actual content via [`collect_component_versions`]: components
/// with a retained live-world entry (unregistered or future-version data)
/// keep that version, everything else records the registry's current
/// version, and the key disappears when no entry remains. Versions reflect
/// the registry's current schema, matching the load-side rule that
/// migrated/validated data sits at the registry version.
pub fn save_scene_with_registry_to(
    source: &dyn crate::content::ContentSource,
    world: &World,
    name: &str,
    scene_path: &str,
    registry: &ComponentRegistry,
) -> anyhow::Result<()> {
    let value = scene_value_with_registry(world, name, registry)?;
    write_scene_value(source, &value, scene_path)
}

fn write_scene_value(
    source: &dyn crate::content::ContentSource,
    value: &Value,
    scene_path: &str,
) -> anyhow::Result<()> {
    let contents = serde_json::to_string_pretty(value)?;
    source
        .write(scene_path, contents.as_bytes())
        .with_context(|| format!("could not write scene '{scene_path}'"))
}

fn read_scene_text(
    source: &dyn crate::content::ContentSource,
    scene_path: &str,
) -> anyhow::Result<String> {
    let bytes = source
        .read(scene_path)
        .with_context(|| format!("could not read scene '{scene_path}'"))?;
    String::from_utf8(bytes).with_context(|| format!("scene '{scene_path}' is not UTF-8 text"))
}

fn parse_scene(contents: &str, scene_path: &str) -> anyhow::Result<SceneFile> {
    let value: Value = serde_json::from_str(contents)
        .with_context(|| format!("could not parse scene '{scene_path}'"))?;
    let value = migrate_scene(value)?;
    let scene: SceneFile = serde_json::from_value(value)
        .with_context(|| format!("invalid scene structure in '{scene_path}'"))?;
    if scene.name.trim().is_empty() {
        bail!("scene name must not be empty in '{scene_path}'");
    }
    Ok(scene)
}

fn world_from_scene(
    scene: SceneFile,
    scene_path: &str,
    source: &dyn crate::content::ContentSource,
) -> anyhow::Result<World> {
    let registry = ComponentRegistry::new();
    let asset_aliases = parse_asset_aliases(&scene.extensions)?;
    let mut world = World {
        version: SNAPSHOT_VERSION,
        viewport: scene.viewport,
        camera: scene.camera,
        lights: scene.lights,
        extensions: scene.extensions,
        asset_aliases,
        ..World::default()
    };
    let mut entities = BTreeMap::new();
    let mut highest_id = 0;
    for entity in scene.entities {
        if entity.id == 0 {
            bail!("scene entity IDs must be positive in {scene_path}");
        }
        if entity.name.trim().is_empty() {
            bail!("scene entity {} has an empty name", entity.id);
        }
        let mut transform = Transform::default();
        let mut sprite: Option<Sprite> = None;
        let mut model = None;
        let mut script = None;
        let mut extensions = BTreeMap::new();
        for (id, raw) in entity.components {
            let Some(descriptor) = registry.resolve(&id) else {
                extensions.insert(id, raw);
                continue;
            };
            let component = descriptor
                .deserialize(&raw)
                .map_err(|error| anyhow::anyhow!("component '{id}': {error}"))?;
            match component {
                ComponentValue::Transform(value) => transform = value,
                ComponentValue::Sprite(value) => sprite = Some(value),
                ComponentValue::Model(value) => model = Some(value),
                ComponentValue::Script(value) => script = Some(load_script(value, source)?),
            }
        }
        let id = entity.id;
        let value = Entity {
            id,
            name: entity.name,
            transform,
            sprite,
            model,
            script,
            extensions,
        };
        if entities.insert(id, value).is_some() {
            bail!("duplicate scene entity ID {id} in {scene_path}");
        }
        highest_id = highest_id.max(id);
    }
    world.entities = entities;
    world.next_entity_id = highest_id.saturating_add(1).max(1);
    Ok(world)
}

pub fn scene_value(world: &World, name: &str) -> anyhow::Result<Value> {
    scene_value_inner(world, name, None)
}

/// Like [`scene_value`] but rebuilds the [`COMPONENT_VERSIONS_KEY`] table
/// from actual content (see [`save_scene_with_registry`]).
pub fn scene_value_with_registry(
    world: &World,
    name: &str,
    registry: &ComponentRegistry,
) -> anyhow::Result<Value> {
    scene_value_inner(world, name, Some(registry))
}

fn scene_value_inner(
    world: &World,
    name: &str,
    version_registry: Option<&ComponentRegistry>,
) -> anyhow::Result<Value> {
    if name.trim().is_empty() {
        bail!("scene name must not be empty");
    }
    let core_registry = ComponentRegistry::new();
    let registry = version_registry.unwrap_or(&core_registry);
    let mut extensions = world.extensions.clone();
    if !world.asset_aliases.is_empty() {
        extensions.insert(
            "res".to_string(),
            serde_json::to_value(&world.asset_aliases)?,
        );
    }
    if let Some(version_registry) = version_registry {
        let versions = collect_component_versions(world, version_registry);
        if versions.is_empty() {
            extensions.remove(COMPONENT_VERSIONS_KEY);
        } else {
            extensions.insert(COMPONENT_VERSIONS_KEY.to_string(), Value::Object(versions));
        }
    }
    let mut entities = Vec::new();
    for entity in world.entities.values() {
        let mut components = entity.extensions.clone();
        components.insert(
            "core.transform".to_string(),
            registry
                .resolve("core.transform")
                .expect("core.transform is registered")
                .serialize(&ComponentValue::Transform(entity.transform))
                .map_err(|error| anyhow::anyhow!(error))?,
        );
        if let Some(sprite) = &entity.sprite {
            components.insert(
                "core.sprite".to_string(),
                registry
                    .resolve("core.sprite")
                    .expect("core.sprite is registered")
                    .serialize(&ComponentValue::Sprite(sprite.clone()))
                    .map_err(|error| anyhow::anyhow!(error))?,
            );
        }
        if let Some(model) = &entity.model {
            components.insert(
                "core.model".to_string(),
                registry
                    .resolve("core.model")
                    .expect("core.model is registered")
                    .serialize(&ComponentValue::Model(model.clone()))
                    .map_err(|error| anyhow::anyhow!(error))?,
            );
        }
        if let Some(script) = &entity.script {
            let component = ScriptComponent {
                source: script.source_path.clone(),
                inline: script.source_path.is_none().then(|| script.source.clone()),
            };
            components.insert(
                "core.script".to_string(),
                registry
                    .resolve("core.script")
                    .expect("core.script is registered")
                    .serialize(&ComponentValue::Script(component))
                    .map_err(|error| anyhow::anyhow!(error))?,
            );
        }
        entities.push(SceneEntity {
            id: entity.id,
            name: entity.name.clone(),
            components,
        });
    }
    Ok(serde_json::to_value(SceneFile {
        format: SCENE_FORMAT.to_string(),
        version: SCENE_VERSION,
        name: name.to_string(),
        viewport: world.viewport.clone(),
        camera: world.camera.clone(),
        lights: world.lights.clone(),
        extensions,
        entities,
    })?)
}

/// Dynamic component id -> version for the scene version table, as a JSON
/// object mirroring actual content:
///
/// - a dynamic component in use keeps the world's retained entry when one
///   survives the session load (unregistered-at-load or future-version
///   data); otherwise it records the registry's current version;
/// - an unregistered component keeps a retained entry verbatim (the
///   registry does not know its version) and gains no entry without one;
/// - retained entries whose component no longer appears on any entity are
///   dropped, and unused components never gain an entry.
fn collect_component_versions(
    world: &World,
    registry: &ComponentRegistry,
) -> serde_json::Map<String, Value> {
    let retained = world
        .extensions
        .get(COMPONENT_VERSIONS_KEY)
        .and_then(Value::as_object);
    let mut versions: BTreeMap<String, Value> = BTreeMap::new();
    for entity in world.entities.values() {
        for id in entity.extensions.keys() {
            if let Some(descriptor) = registry.resolve(id) {
                if descriptor.is_dynamic() {
                    let version = retained
                        .and_then(|table| table.get(id.as_str()))
                        .and_then(Value::as_u64)
                        .filter(|version| *version <= u64::from(u32::MAX))
                        .map(|version| version as u32)
                        .unwrap_or(descriptor.version);
                    versions.insert(id.to_string(), json!(version));
                }
            } else if let Some(version) = retained.and_then(|table| table.get(id.as_str())) {
                versions.insert(id.to_string(), version.clone());
            }
        }
    }
    versions
        .into_iter()
        .collect::<serde_json::Map<String, Value>>()
}

pub fn migrate_scene(mut value: Value) -> anyhow::Result<Value> {
    let version = value
        .get("version")
        .and_then(Value::as_u64)
        .ok_or_else(|| anyhow::anyhow!("scene version must be an integer"))?;
    match version {
        1 => migrate_scene_v1_to_v2(&mut value),
        2 => Ok(()),
        _ => bail!("unsupported scene version {version}; expected 1 or 2"),
    }?;
    let format = value
        .get("format")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("scene format must be a string"))?;
    if format != SCENE_FORMAT {
        bail!("unsupported scene format '{format}'");
    }
    Ok(value)
}

fn migrate_scene_v1_to_v2(value: &mut Value) -> anyhow::Result<()> {
    let root = value
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("scene must be an object"))?;
    if root.get("format").and_then(Value::as_str) != Some(SCENE_FORMAT) {
        bail!("scene format must be '{SCENE_FORMAT}'");
    }
    root.insert("version".to_string(), json!(2));
    root.entry("extensions".to_string())
        .or_insert_with(|| json!({}));
    let entities = root
        .get_mut("entities")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| anyhow::anyhow!("scene entities must be an array"))?;
    for entity in entities {
        let entity = entity
            .as_object_mut()
            .ok_or_else(|| anyhow::anyhow!("scene entity must be an object"))?;
        let components = entity
            .get_mut("components")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| anyhow::anyhow!("scene entity components must be an object"))?;
        let old = std::mem::take(components);
        for (id, component) in old {
            let id = match id.as_str() {
                "transform" => "core.transform".to_string(),
                "sprite" => "core.sprite".to_string(),
                "model" => "core.model".to_string(),
                "script" => "core.script".to_string(),
                other => other.to_string(),
            };
            components.insert(id, component);
        }
    }
    Ok(())
}

pub fn load_snapshot(contents: &str) -> anyhow::Result<World> {
    let value: Value = serde_json::from_str(contents)?;
    snapshot_from_value(value)
}

pub fn snapshot_from_value(value: Value) -> anyhow::Result<World> {
    let value = migrate_snapshot(value)?;
    Ok(serde_json::from_value(value)?)
}

pub fn migrate_snapshot(mut value: Value) -> anyhow::Result<Value> {
    let version = value
        .get("version")
        .and_then(Value::as_u64)
        .ok_or_else(|| anyhow::anyhow!("snapshot version must be an integer"))?;
    match version {
        1 => {
            let root = value
                .as_object_mut()
                .ok_or_else(|| anyhow::anyhow!("snapshot must be an object"))?;
            root.insert("version".to_string(), json!(2));
            root.entry("extensions".to_string())
                .or_insert_with(|| json!({}));
            if let Some(entities) = root.get_mut("entities").and_then(Value::as_object_mut) {
                for entity in entities.values_mut() {
                    let entity = entity
                        .as_object_mut()
                        .ok_or_else(|| anyhow::anyhow!("snapshot entity must be an object"))?;
                    entity
                        .entry("extensions".to_string())
                        .or_insert_with(|| json!({}));
                }
            }
        }
        2 => {}
        _ => bail!("unsupported snapshot version {version}; expected 1 or 2"),
    }
    Ok(value)
}

fn parse_asset_aliases(
    extensions: &BTreeMap<String, Value>,
) -> anyhow::Result<BTreeMap<String, String>> {
    let Some(value) = extensions.get("res") else {
        return Ok(BTreeMap::new());
    };
    let Some(map) = value.as_object() else {
        bail!("scene extensions.res must be an object of alias -> workspace-relative path");
    };
    let mut aliases = BTreeMap::new();
    for (alias, target) in map {
        if !crate::workspace::is_asset_alias(alias) {
            bail!(
                "scene extensions.res alias '{alias}' is invalid; use 1-64 letters, digits, '-', '_', or '.' without '..'"
            );
        }
        let Some(target) = target.as_str() else {
            bail!("scene extensions.res alias '{alias}' must map to a string path");
        };
        if !crate::workspace::is_workspace_relative(target) {
            bail!("scene extensions.res alias '{alias}' must map to a workspace-relative path");
        }
        aliases.insert(alias.to_string(), target.to_string());
    }
    Ok(aliases)
}

fn load_script(
    component: ScriptComponent,
    source: &dyn crate::content::ContentSource,
) -> anyhow::Result<ScriptState> {
    if let Some(raw_path) = &component.source {
        if !crate::workspace::is_workspace_relative(raw_path) {
            bail!("scene script path '{raw_path}' must stay inside the content root");
        }
        let bytes = source.read(raw_path).with_context(|| {
            format!(
                "could not read scene script '{raw_path}'; compile the project's TypeScript first"
            )
        })?;
        let text = String::from_utf8(bytes)
            .with_context(|| format!("scene script '{raw_path}' is not UTF-8 text"))?;
        Ok(ScriptState {
            source: text,
            source_path: Some(raw_path.clone()),
            enabled: true,
            last_error: None,
        })
    } else {
        Ok(ScriptState {
            source: component
                .inline
                .ok_or_else(|| anyhow::anyhow!("script requires source or inline"))?,
            source_path: None,
            enabled: true,
            last_error: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::{ComponentDescriptor, PropertyField, PropertySchema, PropertyType};
    use crate::content::{ContentSource, DirectoryContentSource};
    use crate::engine::{Entity, Transform};
    use serde_json::json;
    use std::path::Path;

    /// A directory source over the crate directory, which is the working
    /// directory of the test binary.
    fn crate_source() -> DirectoryContentSource {
        DirectoryContentSource::new(std::env::current_dir().expect("cwd"), true)
            .expect("open the crate directory")
    }

    fn health_descriptor() -> ComponentDescriptor {
        ComponentDescriptor::dynamic(
            "game.health",
            None,
            "game.test",
            2,
            PropertySchema::new(
                "Health",
                "Dynamic test component",
                vec![
                    PropertyField::new("hp", PropertyType::Number, false)
                        .default(json!(100))
                        .range(0.0, 1000.0),
                ],
            ),
        )
    }

    fn world_with_entity(component_id: &str, value: Value) -> World {
        let mut world = World::default();
        let mut extensions = BTreeMap::new();
        extensions.insert(component_id.to_string(), value);
        world.entities.insert(
            1,
            Entity {
                id: 1,
                name: "a".into(),
                transform: Transform::default(),
                sprite: None,
                model: None,
                script: None,
                extensions,
            },
        );
        world.next_entity_id = 2;
        world
    }

    #[test]
    fn registry_aware_save_writes_component_versions_for_used_components() {
        let mut registry = ComponentRegistry::new();
        registry.register(health_descriptor()).expect("register");
        let world = world_with_entity("game.health", json!({ "hp": 10 }));
        let value = scene_value_with_registry(&world, "versions", &registry).expect("scene value");
        assert_eq!(
            value["extensions"][COMPONENT_VERSIONS_KEY]["game.health"],
            json!(2),
            "the used dynamic component records its registry version"
        );
    }

    #[test]
    fn registry_aware_save_omits_the_version_table_when_unused() {
        let mut registry = ComponentRegistry::new();
        registry.register(health_descriptor()).expect("register");
        let mut world = World::default();
        // A stale table carried through a round trip must not survive a
        // registry-aware save when no dynamic component is used anymore.
        world
            .extensions
            .insert(COMPONENT_VERSIONS_KEY.to_string(), json!({ "gone": 1 }));
        let value = scene_value_with_registry(&world, "plain", &registry).expect("scene value");
        assert!(
            value["extensions"].get(COMPONENT_VERSIONS_KEY).is_none(),
            "no used dynamic components means no version table: {}",
            value["extensions"]
        );
        // Unregistered keys without a retained entry never get one either.
        let world = world_with_entity("vendor.custom", json!({ "kept": true }));
        let value = scene_value_with_registry(&world, "vendor", &registry).expect("scene value");
        assert!(
            value["extensions"].get(COMPONENT_VERSIONS_KEY).is_none(),
            "unregistered component keys are outside the version table"
        );
    }

    #[test]
    fn registry_aware_save_keeps_retained_versions_for_live_data() {
        let mut registry = ComponentRegistry::new();
        registry.register(health_descriptor()).expect("register");
        let mut world = world_with_entity("game.health", json!({ "hp": 55, "futureField": true }));
        world.entities.insert(
            2,
            Entity {
                id: 2,
                name: "b".into(),
                transform: Transform::default(),
                sprite: None,
                model: None,
                script: None,
                extensions: BTreeMap::from([(
                    "vendor.custom".to_string(),
                    json!({ "kept": true }),
                )]),
            },
        );
        world.next_entity_id = 3;
        // Retained entries as the session load leaves them: a future version
        // for the registered component and any version for the unregistered
        // one.
        world.extensions.insert(
            COMPONENT_VERSIONS_KEY.to_string(),
            json!({ "game.health": 9, "vendor.custom": 3 }),
        );
        let value = scene_value_with_registry(&world, "retained", &registry).expect("scene value");
        assert_eq!(
            value["extensions"][COMPONENT_VERSIONS_KEY]["game.health"],
            json!(9),
            "a retained future version wins over the registry version"
        );
        assert_eq!(
            value["extensions"][COMPONENT_VERSIONS_KEY]["vendor.custom"],
            json!(3),
            "an unregistered component keeps its retained version"
        );
        assert_eq!(
            value["entities"][0]["components"]["game.health"],
            json!({ "hp": 55, "futureField": true }),
            "future-version data is written verbatim"
        );
    }

    #[test]
    fn registry_aware_save_drops_retained_entries_without_live_data() {
        let mut registry = ComponentRegistry::new();
        registry.register(health_descriptor()).expect("register");
        let mut world = world_with_entity("vendor.custom", json!({ "kept": true }));
        world.extensions.insert(
            COMPONENT_VERSIONS_KEY.to_string(),
            json!({ "game.health": 9, "vendor.custom": 3, "game.gone": 5 }),
        );
        let value = scene_value_with_registry(&world, "drop", &registry).expect("scene value");
        assert_eq!(
            value["extensions"][COMPONENT_VERSIONS_KEY],
            json!({ "vendor.custom": 3 }),
            "entries without instances are dropped and the unused registered component gains no entry"
        );
    }

    #[test]
    fn plain_save_omits_the_version_table() {
        let mut registry = ComponentRegistry::new();
        registry.register(health_descriptor()).expect("register");
        let world = world_with_entity("game.health", json!({ "hp": 10 }));
        let value = scene_value(&world, "plain").expect("scene value");
        assert!(
            value["extensions"].get(COMPONENT_VERSIONS_KEY).is_none(),
            "the registry-less save never injects the table"
        );
        let source = crate_source();
        let path = scratch_file("plain-save");
        save_scene_to(&source, &world, "plain", &path).expect("save scene");
    }

    /// A source-relative scratch file inside the crate's ignored target
    /// directory.
    fn scratch_file(label: &str) -> String {
        let directory = crate::scratch::scratch_dir(Path::new(env!("CARGO_MANIFEST_DIR")), label);
        let relative = directory
            .strip_prefix(std::env::current_dir().expect("cwd"))
            .expect("scratch directories live below the crate directory");
        relative
            .join("scene.mnsc")
            .to_string_lossy()
            .replace('\\', "/")
    }

    #[test]
    fn load_reads_scene_asset_aliases() {
        // Anchor on the repository root (two levels above the crate).
        let source =
            DirectoryContentSource::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."), true)
                .expect("open the repository root");
        let world = load_scene_from(&source, "testing/assets/benchmark-3d.mnsc")
            .expect("benchmark scene loads");
        assert_eq!(
            world.asset_aliases.get("terrain").map(String::as_str),
            Some("testing/assets/benchmark.mnec")
        );
        assert_eq!(
            validate_scene_from(&source, "testing/assets/benchmark-3d.mnsc").expect("validate"),
            world.entities.len(),
            "validation without script sources agrees on the entity count"
        );
    }

    #[test]
    fn scene_save_roundtrips_asset_aliases() {
        let mut world = World::default();
        world
            .asset_aliases
            .insert("hero".to_string(), "assets/hero.mnec".to_string());
        let source = crate_source();
        let path = scratch_file("aliases");
        save_scene_to(&source, &world, "aliases", &path).expect("save scene");
        let value: Value = serde_json::from_slice(&source.read(&path).expect("read saved scene"))
            .expect("parse saved scene");
        assert_eq!(
            value["extensions"]["res"]["hero"],
            json!("assets/hero.mnec")
        );
        let loaded = load_scene_from(&source, &path).expect("reload scene");
        assert_eq!(
            loaded.asset_aliases.get("hero").map(String::as_str),
            Some("assets/hero.mnec")
        );
    }

    #[test]
    fn invalid_alias_tables_are_rejected() {
        let mut world = World::default();
        world
            .extensions
            .insert("res".to_string(), json!({ "bad path": "assets/hero.mnec" }));
        let source = crate_source();
        let path = scratch_file("aliases-bad");
        save_scene_to(&source, &world, "aliases", &path).expect("save scene");
        let error = load_scene_from(&source, &path).expect_err("invalid alias table must fail");
        assert!(error.to_string().contains("invalid"));
    }

    #[test]
    fn scene_paths_cannot_escape_the_content_root() {
        let source = crate_source();
        for path in ["../secret.mnsc", "/etc/passwd", "C:/Windows/win.ini", ""] {
            assert!(
                load_scene_from(&source, path).is_err(),
                "'{path}' must be rejected"
            );
            assert!(save_scene_to(&source, &World::default(), "x", path).is_err());
        }
        assert!(
            load_scene_from(&source, "target/no-such-scene.mnsc").is_err(),
            "a missing scene is an error"
        );
    }
}
