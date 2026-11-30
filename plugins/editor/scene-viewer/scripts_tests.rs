//! Tests for the compiler-diagnostic conversion, the raw-output tail, and the
//! diagnostic-file -> entity mapping. Pure functions only; no build is
//! started here.

use std::collections::BTreeMap;

use serde_json::json;

use moni_core::engine::{Entity, ScriptState, Transform, World};
use moni_core::scripting::{ScriptCompileError, ScriptDiagnostic as CompilerDiagnostic};

use super::{
    OUTPUT_TAIL_CHARS, diagnostics_from_compile_error, find_entity_by_script_source, output_tail,
};

fn entity(id: u64, source_path: Option<&str>, source: Option<&str>) -> (u64, Entity) {
    (
        id,
        Entity {
            id,
            name: format!("entity-{id}"),
            transform: Transform::default(),
            sprite: None,
            model: None,
            script: source_path.or(source).map(|source| ScriptState {
                source: source.to_string(),
                source_path: source_path.map(str::to_string),
                enabled: true,
                last_error: None,
            }),
            extensions: BTreeMap::new(),
        },
    )
}

fn world_with(entities: Vec<(u64, Entity)>) -> World {
    let next_entity_id = entities.iter().map(|(id, _)| *id).max().unwrap_or(0) + 1;
    let mut world = World::default();
    for (id, entity) in entities {
        world.entities.insert(id, entity);
    }
    world.next_entity_id = next_entity_id;
    world
}

#[test]
fn compiler_diagnostics_keep_the_panel_shape() {
    let syntax = ScriptCompileError::Syntax(vec![
        CompilerDiagnostic {
            path: "scripts/player.ts".to_string(),
            line: 12,
            column: 5,
            message: "Type 'number' is not assignable to type 'string'.".to_string(),
        },
        CompilerDiagnostic {
            path: "scripts/enemy.ts".to_string(),
            line: 3,
            column: 1,
            message: "unexpected token".to_string(),
        },
    ]);
    let diagnostics = diagnostics_from_compile_error(&syntax);
    assert_eq!(diagnostics.len(), 2, "every syntax error reaches the panel");
    assert_eq!(diagnostics[0].file, "scripts/player.ts");
    assert_eq!(diagnostics[0].line, 12);
    assert_eq!(diagnostics[0].col, 5);
    assert_eq!(diagnostics[0].code, "SWC");
    assert_eq!(
        diagnostics[0].message,
        "Type 'number' is not assignable to type 'string'."
    );

    let module = ScriptCompileError::ModuleSyntax(CompilerDiagnostic {
        path: "scripts/main.ts".to_string(),
        line: 2,
        column: 9,
        message: "module syntax is not available".to_string(),
    });
    let diagnostics = diagnostics_from_compile_error(&module);
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].line, 2);

    let internal = ScriptCompileError::Internal("compiler exploded".to_string());
    let diagnostics = diagnostics_from_compile_error(&internal);
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].file, "(compiler)");
    assert_eq!(diagnostics[0].message, "compiler exploded");
}

#[test]
fn locate_matches_script_source_paths_by_suffix() {
    // Path-loaded scene scripts carry `source_path` (the raw `core.script`
    // source field), which is the primary match target.
    let world = world_with(vec![
        entity(1, Some("build/main.js"), None),
        entity(2, Some("scripts/player.ts"), None),
    ]);
    assert_eq!(
        find_entity_by_script_source(&world, "scripts/player.ts"),
        Some(2)
    );
    assert_eq!(
        find_entity_by_script_source(&world, "project/scripts/player.ts"),
        Some(2),
        "a deeper diagnostic path still matches by suffix"
    );
    assert_eq!(
        find_entity_by_script_source(&world, "player.ts"),
        Some(2),
        "a bare file name matches by suffix"
    );
    assert_eq!(
        find_entity_by_script_source(&world, "scripts/main.ts"),
        None,
        "a compiled build/main.js source does not claim a .ts error"
    );
    assert_eq!(
        find_entity_by_script_source(&world, "scripts/other.ts"),
        None
    );

    // Inline attached sources are claimed only when they look like paths,
    // never when they are code.
    let inline = world_with(vec![entity(
        1,
        None,
        Some("function tick(ctx, dt) { return; }"),
    )]);
    assert_eq!(
        find_entity_by_script_source(&inline, "scripts/main.ts"),
        None
    );
    let path_like = world_with(vec![entity(1, None, Some("scripts/inline.ts"))]);
    assert_eq!(
        find_entity_by_script_source(&path_like, "scripts/inline.ts"),
        Some(1)
    );
}

#[test]
fn locate_prefers_the_lowest_matching_entity() {
    let world = world_with(vec![
        entity(7, Some("scripts/main.ts"), None),
        entity(3, Some("game/scripts/main.ts"), None),
    ]);
    assert_eq!(
        find_entity_by_script_source(&world, "scripts/main.ts"),
        Some(3),
        "both entities reference the file; the lower id wins"
    );
}

#[test]
fn entities_without_scripts_never_match() {
    let world = world_with(vec![entity(1, None, None)]);
    assert_eq!(find_entity_by_script_source(&world, "anything.ts"), None);
}

#[test]
fn output_tail_is_bounded_and_starts_on_a_line_boundary() {
    let text = "line\n".repeat(OUTPUT_TAIL_CHARS / 5 + 10);
    let tail = output_tail(&text, OUTPUT_TAIL_CHARS);
    assert!(tail.chars().count() <= OUTPUT_TAIL_CHARS);
    assert!(
        tail.starts_with("line\n"),
        "the first partial line is dropped"
    );
    assert!(tail.ends_with("line\n"));
    assert_eq!(output_tail("short", OUTPUT_TAIL_CHARS), "short");
}

#[test]
fn world_json_round_trip_keeps_script_state_shape() {
    // The mapping reads the same `ScriptState` the world serializes; this
    // pins the field shape the panel depends on.
    let world = world_with(vec![entity(1, Some("build/main.js"), None)]);
    let value = serde_json::to_value(&world).expect("world serializes");
    assert_eq!(
        value["entities"]["1"]["script"],
        json!({
            "source": "build/main.js",
            "source_path": "build/main.js",
            "enabled": true,
            "last_error": null,
        }),
        "path-loaded scripts keep the raw path beside the read source"
    );
}
