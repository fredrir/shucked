use std::fs;
use std::path::Path;

use assert_cmd::Command;
use serde_json::Value;

fn shucked(root: &Path) -> Command {
    let home = root.join("home");
    let mut cmd = Command::cargo_bin("shucked").unwrap();
    cmd.current_dir(root)
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("XDG_CONFIG_HOME", root.join("xdg-config"))
        .env("XDG_CACHE_HOME", root.join("xdg-cache"))
        .env("APPDATA", root.join("appdata").join("Roaming"))
        .env("LOCALAPPDATA", root.join("appdata").join("Local"))
        .env("SHUCKED_CONFIG_HOME", root.join("user-config"));
    for name in [
        "SHUCKED_CACHE_DIR",
        "SHUCKED_OUTPUT_FORMAT",
        "SHUCK_SHELLCHECK_COMPAT",
        "FORCE_COLOR",
        "CLICOLOR_FORCE",
        "CLICOLOR",
        "NO_COLOR",
    ] {
        cmd.env_remove(name);
    }
    cmd
}

fn check(root: &Path, extra: &[&str]) -> Vec<Value> {
    let output = shucked(root)
        .env("SHUCKED_CACHE_DIR", root.join("cache"))
        .args(["check", ".", "--select", "C001", "--output-format", "json"])
        .args(extra)
        .output()
        .unwrap();
    assert!(matches!(output.status.code(), Some(0 | 1)), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

const COMMON: &str = r#"#!/usr/bin/env bash
SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd -- "$SCRIPT_DIR/.." && pwd)"
ADMIN_DIR="$ROOT_DIR/apps/admin"
BACKUP_DIR="$ROOT_DIR/.backups"
"#;
const CONSUMER: &str = r#"#!/usr/bin/env bash
source "$(dirname -- "${BASH_SOURCE[0]}")/_common.sh"
backup_sanity() {
  local target=production
  local backup_path="$BACKUP_DIR/$target/archive.tar.gz"
  ( cd "$ADMIN_DIR"; printf '%s\n' "$backup_path" )
}
if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
  backup_sanity "$@"
fi
"#;

#[test]
fn workspace_consumers_keep_shared_assignments_and_unsafe_fixes_intact() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("_common.sh"), COMMON).unwrap();
    fs::write(root.path().join("backup-sanity"), CONSUMER).unwrap();
    assert!(check(root.path(), &[]).is_empty());
    assert!(check(root.path(), &["--fix", "--unsafe-fixes"]).is_empty());
    shucked(root.path())
        .args(["check", ".", "--select", "C001", "--add-ignore"])
        .assert()
        .success();
    assert_eq!(
        fs::read_to_string(root.path().join("_common.sh")).unwrap(),
        COMMON
    );
}

#[test]
fn workspace_usage_refreshes_cached_helpers_when_consumers_change() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("_common.sh"), "ADMIN_DIR=/srv/admin\n").unwrap();
    let consumer = root.path().join("consumer.sh");
    fs::write(&consumer, "source ./_common.sh\n").unwrap();
    assert_eq!(check(root.path(), &[]).len(), 1);
    fs::write(&consumer, "source ./_common.sh\necho \"$ADMIN_DIR\"\n").unwrap();
    assert!(check(root.path(), &[]).is_empty());
    assert!(check(root.path(), &[]).is_empty());
    fs::write(&consumer, "source ./_common.sh\n").unwrap();
    assert_eq!(check(root.path(), &[]).len(), 1);
    fs::write(&consumer, "source ./_common.sh\necho \"$ADMIN_DIR\"\n").unwrap();
    assert!(check(root.path(), &[]).is_empty());
    fs::remove_file(consumer).unwrap();
    assert_eq!(check(root.path(), &[]).len(), 1);
}

#[test]
fn workspace_usage_respects_source_order_and_variable_shadows() {
    for consumer in [
        "echo \"$ADMIN_DIR\"\nsource ./_common.sh\n",
        "source ./_common.sh\nADMIN_DIR=other\necho \"$ADMIN_DIR\"\n",
        "source ./_common.sh\nf() { local ADMIN_DIR=other; echo \"$ADMIN_DIR\"; }; f\n",
        "echo \"$ADMIN_DIR\"\n",
        "( source ./_common.sh )\necho \"$ADMIN_DIR\"\n",
    ] {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("_common.sh"), "ADMIN_DIR=/srv/admin\n").unwrap();
        fs::write(root.path().join("consumer.sh"), consumer).unwrap();
        let diagnostics = check(root.path(), &[]);
        assert!(
            diagnostics.iter().any(|d| d["filename"] == "_common.sh"),
            "{consumer}: {diagnostics:?}"
        );
    }
}

#[test]
fn workspace_usage_follows_transitive_and_sibling_sources_without_extensions() {
    for bridge in ["source ./values\n", "echo \"$ADMIN_DIR\"\n"] {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("values"), "ADMIN_DIR=/srv/admin\n").unwrap();
        fs::write(root.path().join("bridge"), bridge).unwrap();
        let consumer = if bridge.starts_with("source") {
            "source ./bridge\necho \"$ADMIN_DIR\"\n"
        } else {
            "source ./values\nsource ./bridge\n"
        };
        fs::write(root.path().join("consumer.sh"), consumer).unwrap();
        // Include the extensionless helper explicitly so its diagnostics are reported.
        let output = shucked(root.path())
            .env("SHUCKED_CACHE_DIR", root.path().join("cache"))
            .args([
                "check",
                "consumer.sh",
                "values",
                "--select",
                "C001",
                "--output-format",
                "json",
            ])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    }
}

#[test]
fn workspace_usage_counts_reads_before_the_assignment_takes_effect() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("_common.sh"), "ADMIN_DIR=/srv/admin\n").unwrap();
    fs::write(
        root.path().join("consumer.sh"),
        "source ./_common.sh\nADMIN_DIR=\"$ADMIN_DIR/subdir\"\necho \"$ADMIN_DIR\"\n",
    )
    .unwrap();
    assert!(check(root.path(), &[]).is_empty());
}

#[test]
fn workspace_usage_does_not_guess_unknown_source_options_or_targets() {
    for source in [
        "source \"$(dirname -z -- \"${BASH_SOURCE[0]}\")/_common.sh\"\necho \"$ADMIN_DIR\"\n",
        "source \"$dynamic\"\necho \"$ADMIN_DIR\"\n",
    ] {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("_common.sh"), "ADMIN_DIR=/srv/admin\n").unwrap();
        fs::write(root.path().join("consumer.sh"), source).unwrap();
        assert_eq!(check(root.path(), &[]).len(), 1, "{source}");
    }
}

#[test]
fn workspace_usage_terminates_on_source_cycles() {
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("a.sh"),
        "ADMIN_DIR=/srv/admin\nsource ./b.sh\n",
    )
    .unwrap();
    fs::write(
        root.path().join("b.sh"),
        "source ./a.sh\necho \"$ADMIN_DIR\"\n",
    )
    .unwrap();
    // A recursive source cannot prove a completed import of ADMIN_DIR.
    assert_eq!(check(root.path(), &[]).len(), 1);
}

#[test]
fn workspace_sources_follow_derived_directories_and_cached_target_changes() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("scripts")).unwrap();
    fs::create_dir_all(root.path().join("lib one")).unwrap();
    fs::create_dir_all(root.path().join("lib two")).unwrap();
    for directory in ["lib one", "lib two"] {
        fs::write(
            root.path().join(directory).join("common.sh"),
            "ADMIN_DIR=/srv/admin\n",
        )
        .unwrap();
    }
    let consumer = root.path().join("scripts/backup-sanity");
    let source = r#"#!/usr/bin/env bash
SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd -- "${SCRIPT_DIR}/.." && pwd)"
LIB_DIR="${ROOT_DIR}/lib one"
source "$LIB_DIR/common.sh"
echo "$ADMIN_DIR"
"#;
    fs::write(&consumer, source).unwrap();
    for (content, unused_directory) in [
        (source.to_owned(), "lib two"),
        (source.replace("lib one", "lib two"), "lib one"),
    ] {
        fs::write(&consumer, content).unwrap();
        let diagnostics = check(root.path(), &[]);
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        assert_eq!(
            diagnostics[0]["filename"],
            format!("{unused_directory}/common.sh")
        );
    }
    shucked(root.path())
        .args([
            "check",
            "scripts/backup-sanity",
            "--select",
            "C006",
            "--no-cache",
        ])
        .assert()
        .success();
}

#[cfg(unix)]
#[test]
fn derived_directories_preserve_logical_parent_paths_across_symlinks() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("scripts")).unwrap();
    fs::create_dir_all(root.path().join("elsewhere/child")).unwrap();
    std::os::unix::fs::symlink(
        root.path().join("elsewhere/child"),
        root.path().join("scripts/link"),
    )
    .unwrap();
    for directory in ["scripts", "elsewhere"] {
        fs::write(
            root.path().join(directory).join("common.sh"),
            "ADMIN_DIR=/srv/admin\n",
        )
        .unwrap();
    }
    fs::write(
        root.path().join("scripts/consumer.sh"),
        r#"#!/usr/bin/env bash
SCRIPT_DIR="$(dirname -- "${BASH_SOURCE[0]}")"
LIB_DIR="$(cd -L -- "$SCRIPT_DIR/link/.." && pwd -L)"
source "$LIB_DIR/common.sh"
echo "$ADMIN_DIR"
"#,
    )
    .unwrap();
    let diagnostics = check(root.path(), &[]);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0]["filename"], "elsewhere/common.sh");
}

#[test]
fn workspace_reads_keep_only_the_reaching_assignment_used() {
    for source in [
        "ADMIN_DIR=old\nADMIN_DIR=current\n",
        "ADMIN_DIR=old\ndeclare ADMIN_DIR=current\n",
    ] {
        let root = tempfile::tempdir().unwrap();
        let helper = root.path().join("values.sh");
        fs::write(&helper, source).unwrap();
        fs::write(
            root.path().join("consumer.sh"),
            "source ./values.sh\necho \"$ADMIN_DIR\"\n",
        )
        .unwrap();
        for extra in [&[][..], &[][..], &["--no-cache"][..]] {
            let diagnostics = check(root.path(), extra);
            assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
            assert_eq!(diagnostics[0]["filename"], "values.sh");
            assert_eq!(diagnostics[0]["location"]["row"], 1);
        }
        assert!(check(root.path(), &["--fix", "--unsafe-fixes"]).is_empty());
        assert!(
            fs::read_to_string(helper)
                .unwrap()
                .contains("ADMIN_DIR=current")
        );
    }
}

#[test]
fn workspace_cache_tracks_assignment_identity_when_the_name_stays_used() {
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("values.sh"),
        "ADMIN_DIR=first\nsource ./reader.sh\nADMIN_DIR=last\n",
    )
    .unwrap();
    let reader = root.path().join("reader.sh");
    let consumer = root.path().join("consumer.sh");
    for (reader_text, consumer_text, unused_line) in [
        ("echo \"$ADMIN_DIR\"\n", "source ./values.sh\n", 3),
        (
            "# no read\n",
            "source ./values.sh\necho \"$ADMIN_DIR\"\n",
            1,
        ),
        ("echo \"$ADMIN_DIR\"\n", "source ./values.sh\n", 3),
    ] {
        fs::write(&reader, reader_text).unwrap();
        fs::write(&consumer, consumer_text).unwrap();
        let diagnostics = check(root.path(), &[]);
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        assert_eq!(diagnostics[0]["filename"], "values.sh");
        assert_eq!(diagnostics[0]["location"]["row"], unused_line);
    }
}

#[test]
fn workspace_unset_blocks_previous_values_across_source_boundaries() {
    for (helper, reset, consumer, expected_line) in [
        (
            "ADMIN_DIR=value\n",
            "unset ADMIN_DIR\n",
            "source ./values.sh\nsource ./reset.sh\necho \"$ADMIN_DIR\"\n",
            1,
        ),
        (
            "ADMIN_DIR=value\nunset ADMIN_DIR\n",
            "",
            "source ./values.sh\necho \"$ADMIN_DIR\"\n",
            1,
        ),
        (
            "ADMIN_DIR=old\nunset ADMIN_DIR\nADMIN_DIR=new\n",
            "",
            "source ./values.sh\necho \"$ADMIN_DIR\"\n",
            1,
        ),
        (
            "ADMIN_DIR=value\n",
            "",
            "source ./values.sh\nunset -v ADMIN_DIR\necho \"$ADMIN_DIR\"\n",
            1,
        ),
    ] {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("values.sh"), helper).unwrap();
        fs::write(root.path().join("reset.sh"), reset).unwrap();
        fs::write(root.path().join("consumer.sh"), consumer).unwrap();
        let diagnostics = check(root.path(), &[]);
        assert_eq!(
            diagnostics.len(),
            1,
            "{helper}\n{reset}\n{consumer}: {diagnostics:?}"
        );
        assert_eq!(diagnostics[0]["filename"], "values.sh");
        assert_eq!(diagnostics[0]["location"]["row"], expected_line);
    }
}

#[test]
fn conditional_writes_and_nonpersistent_unsets_preserve_possible_uses() {
    for (helper, consumer) in [
        (
            "ADMIN_DIR=default\nif enabled; then ADMIN_DIR=other; fi\n",
            "source ./values.sh\necho \"$ADMIN_DIR\"\n",
        ),
        (
            "ADMIN_DIR=value\n",
            "source ./values.sh\n(unset ADMIN_DIR)\necho \"$ADMIN_DIR\"\n",
        ),
        (
            "ADMIN_DIR=value\n",
            "source ./values.sh\nunset -f ADMIN_DIR\necho \"$ADMIN_DIR\"\n",
        ),
        (
            "ADMIN_DIR=value\n",
            "source ./values.sh\nif enabled; then unset ADMIN_DIR; fi\necho \"$ADMIN_DIR\"\n",
        ),
        (
            "ADMIN_DIR=value\n",
            "source ./values.sh\nf() { local ADMIN_DIR=local; unset ADMIN_DIR; }; echo \"$ADMIN_DIR\"\n",
        ),
    ] {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("values.sh"), helper).unwrap();
        fs::write(root.path().join("consumer.sh"), consumer).unwrap();
        assert!(
            check(root.path(), &[])
                .iter()
                .all(|d| d["filename"] != "values.sh"),
            "{helper}\n{consumer}"
        );
    }
}

#[test]
fn adding_an_ignore_keeps_later_workspace_assignment_locations_current() {
    let root = tempfile::tempdir().unwrap();
    let helper = root.path().join("values.sh");
    fs::write(&helper, "ADMIN_DIR=old\nADMIN_DIR=current\n").unwrap();
    fs::write(
        root.path().join("consumer.sh"),
        "source ./values.sh\necho \"$ADMIN_DIR\"\n",
    )
    .unwrap();
    shucked(root.path())
        .args(["check", ".", "--select", "C001", "--add-ignore"])
        .assert()
        .success();
    let source = fs::read_to_string(&helper).unwrap();
    assert_eq!(source.matches("ignore=C001").count(), 1, "{source}");
    assert!(source.contains("ADMIN_DIR=current\n"));
    assert!(check(root.path(), &[]).is_empty());
}

#[test]
fn helper_defined_paths_resolve_later_imports_and_refresh_cached_consumers() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("config")).unwrap();
    for directory in ["lib one", "lib two"] {
        fs::create_dir_all(root.path().join(directory)).unwrap();
        fs::write(
            root.path().join(directory).join("values.sh"),
            "value=shared\n",
        )
        .unwrap();
    }
    let helper = root.path().join("config/paths.sh");
    let paths = r#"#!/usr/bin/env bash
SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd -- "$SCRIPT_DIR/.." && pwd)"
LIB_DIR="$ROOT_DIR/lib one"
"#;
    fs::write(
        root.path().join("consumer.sh"),
        "source ./config/paths.sh\nsource \"${LIB_DIR}/values.sh\"\necho \"$value\"\n",
    )
    .unwrap();
    for (source, unused) in [
        (paths.to_owned(), "lib two"),
        (paths.replace("lib one", "lib two"), "lib one"),
    ] {
        fs::write(&helper, source).unwrap();
        for _ in 0..2 {
            let diagnostics = check(root.path(), &[]);
            assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
            assert_eq!(diagnostics[0]["filename"], format!("{unused}/values.sh"));
        }
        shucked(root.path())
            .args(["check", "consumer.sh", "--select", "C006", "--no-cache"])
            .assert()
            .success();
    }
}

#[test]
fn guarded_and_function_imports_keep_shared_variables_live() {
    for consumer in [
        "if enabled; then source ./values.sh; fi\necho \"$VALUE\"\n",
        "enabled && source ./values.sh\necho \"$VALUE\"\n",
        "load() { source ./values.sh; }; load; echo \"$VALUE\"\n",
        "load() { source ./values.sh; }; enabled && load; echo \"$VALUE\"\n",
    ] {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("values.sh"), "VALUE=shared\n").unwrap();
        fs::write(root.path().join("consumer.sh"), consumer).unwrap();
        assert!(check(root.path(), &[]).is_empty(), "{consumer}");
        assert!(
            check(root.path(), &["--fix", "--unsafe-fixes"]).is_empty(),
            "{consumer}"
        );
        assert_eq!(
            fs::read_to_string(root.path().join("values.sh")).unwrap(),
            "VALUE=shared\n"
        );
    }
}

#[test]
fn loader_local_paths_resolve_helper_usage_and_follow_cached_changes() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("values.sh"), "VALUE=shared\n").unwrap();
    let consumer = root.path().join("consumer.sh");
    let loader = format!(
        "load() {{ local ROOT_DIR='{}'; source \"$ROOT_DIR/values.sh\"; }}\n",
        root.path().display()
    );
    fs::write(&consumer, format!("{loader}load\necho \"$VALUE\"\n")).unwrap();
    assert!(check(root.path(), &[]).is_empty());
    fs::write(&consumer, format!("{loader}echo \"$VALUE\"\n")).unwrap();
    assert!(
        check(root.path(), &[])
            .iter()
            .any(|diagnostic| diagnostic["filename"] == "values.sh")
    );
    fs::write(&consumer, format!("{loader}load\necho \"$VALUE\"\n")).unwrap();
    assert!(check(root.path(), &[]).is_empty());
}

#[test]
fn loader_exports_are_available_only_after_persistent_calls() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("values.sh"), "value=shared\n").unwrap();
    let main = root.path().join("consumer.sh");
    for (body, invocation, expected) in [
        ("source ./values.sh", "load", true),
        ("source ./values.sh", "", false),
        ("source ./values.sh", "(load)", false),
        ("source ./values.sh; unset value", "load", false),
    ] {
        fs::write(
            &main,
            format!("load() {{ {body}; }}\n{invocation}\necho \"$value\"\n"),
        )
        .unwrap();
        let output = shucked(root.path())
            .args([
                "check",
                "consumer.sh",
                "--select",
                "C006",
                "--no-cache",
                "--output-format",
                "json",
            ])
            .output()
            .unwrap();
        assert_eq!(
            output.status.success(),
            expected,
            "{body}; {invocation}: {output:?}"
        );
        if !expected {
            let diagnostics: Vec<Value> = serde_json::from_slice(&output.stdout).unwrap();
            assert!(
                diagnostics
                    .iter()
                    .any(|diagnostic| diagnostic["code"] == "C006")
            );
        }
    }
}

#[test]
fn unknown_sources_keep_possible_reads_of_a_known_import() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("_common.sh"), "ADMIN_DIR=/srv/admin\n").unwrap();
    fs::write(
        root.path().join("consumer.sh"),
        "source ./_common.sh\nsource \"$dynamic\"\necho \"$ADMIN_DIR\"\n",
    )
    .unwrap();
    assert!(check(root.path(), &[]).is_empty());
    fs::write(
        root.path().join("consumer.sh"),
        "source ./_common.sh\nsource \"$dynamic\"\nADMIN_DIR=other\necho \"$ADMIN_DIR\"\n",
    )
    .unwrap();
    assert_eq!(check(root.path(), &[]).len(), 1);
}

#[test]
fn zsh_module_globs_keep_conditional_assignments_live_and_refresh_cached_usage() {
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join(".zshenv"),
        format!("export ZCONF='{}'\n", root.path().display()),
    )
    .unwrap();
    fs::write(
        root.path().join(".zshrc"),
        "for module in \"$ZCONF\"/{0[2-9],[1-9][0-9]}-*.zsh(N); do source \"$module\"; done\n",
    )
    .unwrap();
    fs::write(
        root.path().join("02-utils.zsh"),
        "[[ $OSTYPE == linux* ]] && LINUX=1\n",
    )
    .unwrap();
    fs::write(
        root.path().join("05-plugins.zsh"),
        "source \"$DYNAMIC_PLUGIN\"\n",
    )
    .unwrap();
    assert_eq!(check(root.path(), &[]).len(), 1);
    let aliases = root.path().join("30-aliases.zsh");
    fs::write(
        &aliases,
        "if [[ -n $LINUX ]]; then alias tool=linux-tool; fi\n",
    )
    .unwrap();
    assert!(check(root.path(), &[]).is_empty());
    assert!(check(root.path(), &[]).is_empty());
    let outside = root.path().join("other.zsh");
    fs::rename(&aliases, &outside).unwrap();
    assert_eq!(check(root.path(), &[]).len(), 1);
    fs::rename(&outside, &aliases).unwrap();
    assert!(check(root.path(), &[]).is_empty());
    fs::remove_file(&aliases).unwrap();
    assert_eq!(check(root.path(), &[]).len(), 1);
}

#[test]
fn module_reads_before_the_assignment_do_not_consume_it() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("02-utils.zsh"), "LINUX=1\n").unwrap();
    fs::write(root.path().join("30-aliases.zsh"), "echo $LINUX\n").unwrap();
    let loader = root.path().join("init.zsh");
    for (order, unused) in [("30,02", true), ("02,30", false)] {
        fs::write(&loader, format!("ROOT='{}'\nfor module in \"$ROOT\"/{{{order}}}-*.zsh(N); do source \"$module\"; done\n", root.path().display())).unwrap();
        assert_eq!(
            check(root.path(), &[]).len(),
            usize::from(unused),
            "{order}"
        );
    }
}
