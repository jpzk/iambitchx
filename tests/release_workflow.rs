//! Regression tests for the release pipeline (audit #2 SUP2-01, SUP2-03, R4).
//!
//! The workflow itself only runs on GitHub, so these check the text of
//! release.yml and the docs, and (unix only) run the gate script against a
//! scratch git repo.

const RELEASE_YML: &str = include_str!("../.github/workflows/release.yml");

const STRICT_VERIFY: [&str; 3] = [
    "--repo jpzk/iambitchx",
    "--signer-workflow jpzk/iambitchx/.github/workflows/release.yml",
    "--source-ref refs/tags/v",
];

/// The block of one top-level job (`  name:` up to the next `  other:`).
fn job(name: &str) -> String {
    let head = format!("  {name}:");
    let mut out = String::new();
    let mut inside = false;
    for line in RELEASE_YML.lines() {
        let is_job_head = line.starts_with("  ")
            && !line.starts_with("   ")
            && line.trim_end().ends_with(':')
            && !line.trim_start().starts_with('#');
        if is_job_head {
            inside = line.trim_end() == head;
        }
        if inside {
            out.push_str(line);
            out.push('\n');
        }
    }
    assert!(!out.is_empty(), "release.yml has no job {name}");
    out
}

/// The `needs:` value of a job, flattened.
fn needs(name: &str) -> String {
    job(name)
        .lines()
        .find(|l| l.trim_start().starts_with("needs:"))
        .unwrap_or_default()
        .to_string()
}

#[test]
fn gate_job_checks_tag_on_main_and_version() {
    let gate = job("gate");
    assert!(gate.contains(".github/workflows/release-gate.sh"));
    // the gate must see the history of main
    assert!(gate.contains("fetch-depth: 0"));
    assert!(gate.contains("permissions:\n      contents: read"));
    let script = include_str!("../.github/workflows/release-gate.sh");
    assert!(
        script.contains("git fetch --no-tags origin +refs/heads/main:refs/remotes/origin/main")
    );
    assert!(script.contains("git merge-base --is-ancestor \"$sha\" origin/main"));
    assert!(script.contains("\"$tag\" != \"v$ver\""));
}

#[test]
fn every_job_runs_after_the_gate() {
    for j in ["build", "sbom", "attest", "publish"] {
        assert!(needs(j).contains("gate"), "job {j} does not need gate");
    }
    // attest/publish use !cancelled(); they must still require a passed gate
    for j in ["attest", "publish"] {
        assert!(
            job(j).contains("needs.gate.result == 'success'"),
            "job {j} does not require gate success"
        );
    }
}

#[test]
fn attestations_only_for_v_tags() {
    let attest = job("attest");
    let lines: Vec<&str> = attest.lines().collect();
    let mut seen = 0;
    for (i, l) in lines.iter().enumerate() {
        if !l.contains("uses: actions/attest-") {
            continue;
        }
        seen += 1;
        // the step's `if:` sits between its `- name:` and `uses:`
        let start = (0..i)
            .rev()
            .find(|&k| lines[k].trim_start().starts_with("- "))
            .expect("step start");
        let step = lines[start..i].join("\n");
        assert!(
            step.contains(
                "if: ${{ github.ref_type == 'tag' && startsWith(github.ref, 'refs/tags/v') \
                 && !(github.event_name == 'workflow_dispatch' && inputs.dry_run) }}"
            ),
            "attest step without tag guard:\n{step}\n{l}"
        );
    }
    assert_eq!(seen, 2, "expected 2 attest steps");
}

fn assert_strict(doc: &str, text: &str) {
    let mut found = 0;
    // a command spans lines joined with `\`
    let joined = text.replace("\r\n", "\n").replace("\\\n", " ");
    for line in joined.lines() {
        if let Some(pos) = line.find("gh attestation verify") {
            let cmd = &line[pos..];
            // prose mentions like `gh attestation verify`. are not commands
            if !cmd["gh attestation verify".len()..].starts_with(' ') {
                continue;
            }
            for flag in STRICT_VERIFY {
                assert!(cmd.contains(flag), "{doc}: loose verify command: {cmd}");
            }
            found += 1;
        }
    }
    assert!(found > 0, "{doc}: no gh attestation verify command");
}

#[test]
fn documented_verify_commands_are_strict() {
    assert_strict("SECURITY.md", include_str!("../SECURITY.md"));
    assert_strict("README.md", include_str!("../README.md"));
    assert_strict("docs/release.md", include_str!("../docs/release.md"));
    assert_strict("site/index.html", include_str!("../site/index.html"));
}

#[cfg(unix)]
mod gate_script {
    use std::path::{Path, PathBuf};
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(dir)
            .output()
            .expect("git");
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    struct Repo {
        root: PathBuf,
        work: PathBuf,
        on_main: String,
        off_main: String,
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn setup(tag: &str) -> Repo {
        let root = std::env::temp_dir().join(format!(
            "iambitchx-gate-{}-{tag}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let origin = root.join("origin");
        let work = root.join("work");
        std::fs::create_dir_all(&origin).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        git(&work, &["init", "-q", "-b", "main"]);
        std::fs::write(
            work.join("Cargo.toml"),
            "[package]\nname = \"x\"\nversion = \"0.1.3\"\n\n[package.metadata.x]\nversion = \"9.9.9\"\n",
        )
        .unwrap();
        git(&work, &["add", "."]);
        git(&work, &["commit", "-qm", "main"]);
        let on_main = git(&work, &["rev-parse", "HEAD"]);
        git(&work, &["checkout", "-qb", "develop"]);
        std::fs::write(work.join("evil"), "x").unwrap();
        git(&work, &["add", "."]);
        git(&work, &["commit", "-qm", "develop only"]);
        let off_main = git(&work, &["rev-parse", "HEAD"]);
        git(&origin, &["init", "-q", "--bare"]);
        git(&work, &["remote", "add", "origin", origin.to_str().unwrap()]);
        git(&work, &["push", "-q", "origin", "main", "develop"]);
        // the gate must fetch main itself: drop the local tracking ref
        let _ = Command::new("git")
            .args(["update-ref", "-d", "refs/remotes/origin/main"])
            .current_dir(&work)
            .status();
        Repo { root, work, on_main, off_main }
    }

    fn gate(repo: &Repo, ref_type: &str, name: &str, sha: &str) -> bool {
        git(&repo.work, &["checkout", "-q", sha]);
        let script =
            Path::new(env!("CARGO_MANIFEST_DIR")).join(".github/workflows/release-gate.sh");
        Command::new("bash")
            .arg(script)
            .env("GITHUB_REF_TYPE", ref_type)
            .env("GITHUB_REF_NAME", name)
            .env("GITHUB_SHA", sha)
            .current_dir(&repo.work)
            .status()
            .expect("bash")
            .success()
    }

    #[test]
    fn accepts_matching_tag_on_main() {
        let r = setup("ok");
        assert!(gate(&r, "tag", "v0.1.3", &r.on_main.clone()));
    }

    #[test]
    fn rejects_tag_off_main() {
        let r = setup("off");
        assert!(!gate(&r, "tag", "v0.1.3", &r.off_main.clone()));
    }

    #[test]
    fn rejects_tag_not_matching_cargo_version() {
        let r = setup("ver");
        let sha = r.on_main.clone();
        assert!(!gate(&r, "tag", "v0.1.4", &sha));
        assert!(!gate(&r, "tag", "0.1.3", &sha));
        // must be the [package] version, not another table's
        assert!(!gate(&r, "tag", "v9.9.9", &sha));
    }

    #[test]
    fn branch_dry_run_passes() {
        let r = setup("dry");
        assert!(gate(&r, "branch", "develop", &r.off_main.clone()));
    }
}
