use std::path::{Path, PathBuf};

use shucked_indexer::Indexer;
use shucked_parser::parser::Parser;
use shucked_semantic::{
    CallFactSourceEdge, FileCallFacts, SemanticBuildOptions, SemanticModel, SourceRefKind,
    WorkspaceVariableExplanation, WorkspaceVariableIndex, variable_target,
};

fn model(source: &str) -> SemanticModel {
    let parsed = Parser::new(source).parse();
    assert!(!parsed.is_err(), "{source}");
    let indexer = Indexer::new(source, &parsed);
    SemanticModel::build_with_options(
        &parsed.file,
        source,
        &indexer,
        SemanticBuildOptions {
            resolve_source_closure: false,
            ..Default::default()
        },
    )
}

fn explain(files: &[(&str, &str)], selected: usize, offset: usize) -> WorkspaceVariableExplanation {
    let mut index = WorkspaceVariableIndex::default();
    for (name, source) in files {
        let model = model(source);
        let edges = model
            .source_refs()
            .iter()
            .filter_map(|reference| {
                let SourceRefKind::Literal(path) = &reference.kind else {
                    return None;
                };
                Some(CallFactSourceEdge {
                    path: PathBuf::from("/workspace").join(path.as_str()),
                    span: reference.span,
                    conditional: reference.conditionally_executed,
                    completion_visible: false,
                })
            })
            .collect();
        let calls = FileCallFacts::project_with_source_edges(&model, edges);
        index.insert(
            Path::new("/workspace").join(name),
            &model,
            &calls.source_effects,
        );
    }
    let model = model(files[selected].1);
    let target = model.editor_query().target_at_offset(offset).unwrap();
    let target = variable_target(&model, &target).unwrap();
    assert!(
        index
            .explain(
                &Path::new("/workspace").join(files[selected].0),
                &target,
                &|| true
            )
            .is_none()
    );
    index
        .explain(
            &Path::new("/workspace").join(files[selected].0),
            &target,
            &|| false,
        )
        .unwrap()
}

#[test]
fn selected_assignment_excludes_overwritten_values_and_unrelated_names() {
    let files = [
        ("helper.sh", "VALUE=old\nVALUE=current\n"),
        (
            "main.sh",
            "source helper.sh\necho \"$VALUE\"\nVALUE=own\necho \"$VALUE\"\n",
        ),
        ("unrelated.sh", "VALUE=other\necho \"$VALUE\"\n"),
    ];
    let old = explain(&files, 0, 1);
    assert!(old.references.is_empty());
    let current = explain(&files, 0, 11);
    assert_eq!(current.definitions.len(), 1);
    assert_eq!(current.definitions[0].span.start.offset(), 10);
    assert_eq!(current.references.len(), 1);
    assert_eq!(current.references[0].path, Path::new("/workspace/main.sh"));
    assert_eq!(
        current.references[0].span.start.offset(),
        files[1].1.find("$VALUE").unwrap() + 1
    );
    assert!(!current.incomplete);
}

#[test]
fn read_shows_both_possible_conditional_origins() {
    let files = [
        ("a.sh", "VALUE=a\n"),
        ("b.sh", "VALUE=b\n"),
        (
            "main.sh",
            "source a.sh\nif ready; then source b.sh; fi\necho \"$VALUE\"\n",
        ),
    ];
    let details = explain(&files, 2, files[2].1.find("$VALUE").unwrap() + 2);
    assert_eq!(details.definitions.len(), 2);
    assert_eq!(details.references.len(), 1);
    assert!(details.conditional);
    assert!(!details.incomplete);
}

#[test]
fn called_loader_provides_origin_but_function_locals_do_not_consume_it() {
    let files = [
        ("helper.sh", "VALUE=shared\n"),
        (
            "main.sh",
            "load() { source helper.sh; }\nload\necho \"$VALUE\"\nf() { local VALUE=private; echo \"$VALUE\"; }\nf\n",
        ),
    ];
    let details = explain(&files, 0, 1);
    assert_eq!(details.references.len(), 1);
    assert_eq!(
        details.references[0].span.start.offset(),
        files[1].1.find("$VALUE").unwrap() + 1
    );
}

#[test]
fn unknown_source_keeps_possible_reads_and_marks_partial_results() {
    let files = [
        ("helper.sh", "VALUE=shared\n"),
        (
            "main.sh",
            "source helper.sh\necho \"$VALUE\"\nsource \"$UNKNOWN\"\necho \"$VALUE\"\n",
        ),
    ];
    let details = explain(&files, 0, 1);
    assert_eq!(details.references.len(), 2);
    assert!(details.incomplete);
}

#[test]
fn initializer_read_belongs_to_the_previous_assignment() {
    let files = [(
        "main.sh",
        "VALUE=first\nVALUE=\"$VALUE/next\"\necho \"$VALUE\"\n",
    )];
    let details = explain(&files, 0, files[0].1.find("$VALUE").unwrap() + 2);
    assert_eq!(details.definitions.len(), 1);
    assert_eq!(details.definitions[0].span.start.offset(), 0);
    assert_eq!(details.references.len(), 1);
    assert_eq!(
        details.references[0].span.start.offset(),
        files[0].1.find("$VALUE").unwrap() + 1
    );
}

#[test]
fn inherited_reads_identify_the_callers_assignment() {
    let files = [
        ("helper.sh", "echo \"$VALUE\"\n"),
        ("main.sh", "VALUE=shared\nsource helper.sh\n"),
    ];
    let details = explain(&files, 0, files[0].1.find("$VALUE").unwrap() + 2);
    assert_eq!(details.definitions.len(), 1);
    assert_eq!(details.definitions[0].path, Path::new("/workspace/main.sh"));
    assert_eq!(details.references.len(), 1);
    assert!(!details.incomplete);
}

#[test]
fn unknown_source_before_the_assignment_cannot_hide_reads() {
    // A dynamic source that runs before the value exists cannot read it, so
    // navigation from the assignment stays complete (typical shell startup
    // files source plugins first and set history variables afterwards).
    let files = [(
        "zshrc",
        "source \"$PLUGIN_MANAGER\"\nSAVEHIST=100000\necho \"$SAVEHIST\"\n",
    )];
    let details = explain(&files, 0, 27);
    assert_eq!(details.definitions.len(), 1);
    assert_eq!(details.references.len(), 1);
    assert!(!details.incomplete, "{details:?}");
    assert!(details.unfollowed_sources.is_empty());
}

#[test]
fn earlier_reads_behind_unknown_sources_in_a_loaded_file_cannot_hide_reads() {
    let files = [
        (
            "zshrc",
            "source plugins.zsh\nSAVEHIST=100000\necho \"$SAVEHIST\"\n",
        ),
        ("plugins.zsh", "source \"$PLUGIN\"\necho \"$SAVEHIST\"\n"),
    ];
    let details = explain(&files, 0, "source plugins.zsh\n".len() + 1);
    assert_eq!(details.definitions.len(), 1);
    assert_eq!(details.references.len(), 1);
    assert!(details.references[0].path.ends_with("zshrc"));
    assert!(!details.incomplete, "{details:?}");
    assert!(details.unfollowed_sources.is_empty());
}

#[test]
fn unknown_source_after_the_assignment_is_reported_as_unfollowed() {
    let files = [(
        "zshrc",
        "SAVEHIST=100000\nsource \"$PLUGIN_MANAGER\"\necho \"$SAVEHIST\"\n",
    )];
    let details = explain(&files, 0, 1);
    assert!(details.incomplete);
    assert_eq!(details.unfollowed_sources.len(), 1);
    let unfollowed = &details.unfollowed_sources[0];
    assert!(unfollowed.path.ends_with("zshrc"));
    assert_eq!(unfollowed.span.start.offset(), "SAVEHIST=100000\n".len());
}

#[test]
fn unknown_source_after_a_later_definite_write_does_not_affect_the_earlier_value() {
    let files = [(
        "zshrc",
        "SAVEHIST=1000\necho \"$SAVEHIST\"\nSAVEHIST=100000\nsource \"$PLUGIN_MANAGER\"\n",
    )];
    let first = explain(&files, 0, 1);
    assert_eq!(first.references.len(), 1);
    assert!(!first.incomplete, "{first:?}");
    let second = explain(&files, 0, "SAVEHIST=1000\necho \"$SAVEHIST\"\n".len() + 1);
    assert!(second.incomplete);
    assert_eq!(second.unfollowed_sources.len(), 1);
}

#[test]
fn unknown_source_in_a_sibling_file_that_never_sees_the_value_is_ignored() {
    let files = [
        ("helper.sh", "VALUE=shared\n"),
        (
            "main.sh",
            "source \"$UNKNOWN\"\nsource helper.sh\necho \"$VALUE\"\n",
        ),
    ];
    let details = explain(&files, 0, 1);
    assert_eq!(details.references.len(), 1);
    assert!(!details.incomplete, "{details:?}");
}
