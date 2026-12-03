//! `install.sh`, run for real against a stand-in for `gh` that serves releases from a folder. The
//! "binaries" in those releases are small shell scripts, so they run on any machine, and a
//! stand-in for `uname` lets one machine play all four. No server and no database.

#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};

use sha2::{Digest, Sha256};

const TARGETS: [&str; 4] = [
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "x86_64-unknown-linux-musl",
    "aarch64-unknown-linux-musl",
];

/// Stands in for `gh`: `release list` prints `$RELEASES/tags`, and `release download TAG` copies
/// the files that `--pattern` names from `$RELEASES/TAG` to `--dir`. Each call goes to
/// `$RELEASES/calls`.
const GH: &str = r#"#!/bin/sh
echo "$*" >> "$RELEASES/calls"
case "$1 $2" in
"release list")
    cat "$RELEASES/tags"
    ;;
"release download")
    tag=$3
    shift 3
    dir=
    files=
    while [ $# -gt 0 ]; do
        case "$1" in
        --dir) dir=$2 ;;
        --pattern) files="$files $2" ;;
        esac
        shift 2
    done
    for file in $files; do
        cp "$RELEASES/$tag/$file" "$dir/" || exit 1
    done
    ;;
*)
    echo "the stand-in gh does not know: $*" >&2
    exit 1
    ;;
esac
"#;

/// A home folder, a folder of releases and a folder of stand-ins that goes first on `PATH`.
struct Machine {
    root: PathBuf,
    path: String,
}

impl Machine {
    /// A machine that `uname` reports as `os` on `arch`, with the releases `tags`, newest first.
    /// Each release of this client holds all four files and their sums.
    fn new(os: &str, arch: &str, tags: &[&str]) -> Machine {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "kupan-install-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        for dir in ["bin", "home", "releases"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        let machine = Machine {
            path: format!("{}:/usr/bin:/bin", root.join("bin").display()),
            root,
        };
        machine.program("bin/gh", GH);
        machine.program(
            "bin/uname",
            &format!(
                "#!/bin/sh\ncase \"$1\" in -s) echo {os} ;; -m) echo {arch} ;; *) exit 1 ;; esac\n"
            ),
        );
        fs::write(machine.root.join("releases/tags"), tags.join("\n") + "\n").unwrap();
        for tag in tags {
            if let Some(version) = tag.strip_prefix("kupan-v2/v") {
                machine.release(version);
            }
        }
        machine
    }

    /// Writes an executable file under the machine's root.
    fn program(&self, name: &str, text: &str) {
        let path = self.root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// The release `kupan-v2/v<version>`: four files that each print their version and target, and
    /// `SHA256SUMS` as `sha256sum` writes it.
    fn release(&self, version: &str) {
        let dir = self
            .root
            .join("releases/kupan-v2")
            .join(format!("v{version}"));
        fs::create_dir_all(&dir).unwrap();
        let mut sums = String::new();
        for target in TARGETS {
            let name = format!("kupan-{version}-{target}");
            let text = format!("#!/bin/sh\necho \"kupan {version}\"\n# {target}\n");
            fs::write(dir.join(&name), &text).unwrap();
            let sum: String = Sha256::digest(text.as_bytes())
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            sums.push_str(&format!("{sum}  {name}\n"));
        }
        fs::write(dir.join("SHA256SUMS"), sums).unwrap();
    }

    fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    fn installed(&self) -> PathBuf {
        self.home().join(".local/bin/kupan")
    }

    fn calls(&self) -> String {
        fs::read_to_string(self.root.join("releases/calls")).unwrap_or_default()
    }

    /// Runs `install.sh` with a clean environment, plus `vars`.
    fn install(&self, vars: &[(&str, &str)]) -> Run {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("install.sh");
        let mut command = Command::new("/bin/sh");
        command
            .arg(script)
            .env_clear()
            .env("PATH", &self.path)
            .env("HOME", self.home())
            .env("RELEASES", self.root.join("releases"));
        for (name, value) in vars {
            command.env(name, value);
        }
        Run(command.output().expect("run install.sh"))
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct Run(Output);

impl Run {
    fn stdout(&self) -> String {
        String::from_utf8_lossy(&self.0.stdout).into_owned()
    }

    fn stderr(&self) -> String {
        String::from_utf8_lossy(&self.0.stderr).into_owned()
    }

    #[track_caller]
    fn ok(self) -> Run {
        assert!(
            self.0.status.success(),
            "install.sh failed\nstdout: {}\nstderr: {}",
            self.stdout(),
            self.stderr()
        );
        self
    }

    /// The one line a failure writes, without the `install: ` it starts with.
    #[track_caller]
    fn failure(&self) -> String {
        assert_eq!(self.0.status.code(), Some(1), "stdout: {}", self.stdout());
        let stderr = self.stderr();
        let line = stderr
            .strip_prefix("install: ")
            .unwrap_or_else(|| panic!("stderr does not start with \"install: \": {stderr}"));
        line.trim_end().to_owned()
    }
}

#[test]
fn each_machine_gets_the_file_built_for_it() {
    for (os, arch, target) in [
        ("Darwin", "arm64", "aarch64-apple-darwin"),
        ("Darwin", "x86_64", "x86_64-apple-darwin"),
        ("Linux", "x86_64", "x86_64-unknown-linux-musl"),
        ("Linux", "aarch64", "aarch64-unknown-linux-musl"),
    ] {
        let machine = Machine::new(os, arch, &["kupan-v2/v0.3.0"]);
        machine.install(&[]).ok();
        let text = fs::read_to_string(machine.installed()).unwrap();
        assert!(
            text.ends_with(&format!("# {target}\n")),
            "{os} {arch}: {text}"
        );
        let mode = fs::metadata(machine.installed())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755, "{os} {arch}");
    }
}

#[test]
fn the_newest_release_of_this_client_is_installed_not_the_go_clients() {
    let machine = Machine::new(
        "Linux",
        "x86_64",
        &[
            "kupan/v0.9.0",
            "kupan-v2/v0.3.0",
            "kupan-v2/v0.2.0",
            "kupan/v0.2.0",
        ],
    );
    let run = machine.install(&[]).ok();
    assert!(
        run.stdout().starts_with("Installed kupan 0.3.0 at ")
            && run.stdout().contains("from the release kupan-v2/v0.3.0."),
        "{}",
        run.stdout()
    );
    assert!(
        machine
            .calls()
            .contains("release download kupan-v2/v0.3.0 --repo srcfl/kupan "),
        "{}",
        machine.calls()
    );
}

#[test]
fn kupan_version_picks_a_release_with_or_without_the_v() {
    for version in ["0.2.0", "v0.2.0"] {
        let machine = Machine::new("Darwin", "arm64", &["kupan-v2/v0.3.0", "kupan-v2/v0.2.0"]);
        let run = machine.install(&[("KUPAN_VERSION", version)]).ok();
        assert!(
            run.stdout().starts_with("Installed kupan 0.2.0 at "),
            "{}",
            run.stdout()
        );
        assert!(
            !machine.calls().contains("release list"),
            "{}",
            machine.calls()
        );
    }
}

#[test]
fn kupan_install_dir_picks_the_folder() {
    let machine = Machine::new("Darwin", "arm64", &["kupan-v2/v0.3.0"]);
    let dir = machine.root.join("elsewhere/bin");
    machine
        .install(&[("KUPAN_INSTALL_DIR", dir.to_str().unwrap())])
        .ok();
    assert!(dir.join("kupan").is_file());
    assert!(!machine.installed().exists());
}

#[test]
fn a_file_with_the_wrong_sum_is_not_installed() {
    let machine = Machine::new("Linux", "aarch64", &["kupan-v2/v0.3.0"]);
    let file = machine
        .root
        .join("releases/kupan-v2/v0.3.0/kupan-0.3.0-aarch64-unknown-linux-musl");
    fs::write(&file, "#!/bin/sh\necho tampered\n").unwrap();
    let run = machine.install(&[]);
    assert_eq!(
        run.failure(),
        "kupan-0.3.0-aarch64-unknown-linux-musl does not have the SHA-256 sum that SHA256SUMS \
         gives it; nothing was installed"
    );
    assert!(!machine.installed().exists());
}

#[test]
fn a_file_that_the_sums_do_not_list_is_not_installed() {
    let machine = Machine::new("Linux", "x86_64", &["kupan-v2/v0.3.0"]);
    fs::write(machine.root.join("releases/kupan-v2/v0.3.0/SHA256SUMS"), "").unwrap();
    let run = machine.install(&[]);
    assert!(run.failure().contains("does not list"), "{}", run.stderr());
    assert!(!machine.installed().exists());
}

#[test]
fn it_says_so_when_there_is_no_release_of_this_client() {
    let machine = Machine::new("Darwin", "arm64", &["kupan/v0.2.0", "kupan/v0.1.0"]);
    let run = machine.install(&[]);
    assert_eq!(
        run.failure(),
        "srcfl/kupan has no release of this kupan yet (no tag kupan-v2/v*)"
    );
}

#[test]
fn it_says_so_when_there_is_no_file_for_the_machine() {
    let machine = Machine::new("FreeBSD", "amd64", &["kupan-v2/v0.3.0"]);
    assert!(
        machine
            .install(&[])
            .failure()
            .starts_with("there is no kupan for FreeBSD;")
    );
    let machine = Machine::new("Linux", "riscv64", &["kupan-v2/v0.3.0"]);
    assert!(
        machine
            .install(&[])
            .failure()
            .starts_with("there is no kupan for riscv64;")
    );
    assert_eq!(
        machine.calls(),
        "",
        "it asked gh before it knew the machine"
    );
}

#[test]
fn it_says_how_to_sign_in_until_there_is_a_config_file() {
    let machine = Machine::new("Darwin", "arm64", &["kupan-v2/v0.3.0"]);
    let run = machine.install(&[]).ok();
    assert!(
        run.stdout()
            .contains("pbpaste | kupan login --url https://kupan.launch.sourceful.dev"),
        "{}",
        run.stdout()
    );

    let config = machine.home().join(".config/kupan/config.toml");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(&config, "url = \"https://kupan.launch.sourceful.dev\"\n").unwrap();
    let run = machine.install(&[]).ok();
    assert!(!run.stdout().contains("kupan login"), "{}", run.stdout());
}

#[test]
fn it_says_when_the_folder_is_not_on_the_path() {
    let machine = Machine::new("Darwin", "arm64", &["kupan-v2/v0.3.0"]);
    let run = machine.install(&[]).ok();
    assert!(
        run.stdout().contains("is not on your PATH"),
        "{}",
        run.stdout()
    );

    let path = format!(
        "{}:{}",
        machine.home().join(".local/bin").display(),
        machine.path
    );
    let run = machine.install(&[("PATH", &path)]).ok();
    assert!(!run.stdout().contains("PATH"), "{}", run.stdout());
    assert!(!run.stdout().contains("another kupan"), "{}", run.stdout());
}

#[test]
fn it_names_the_old_go_client_when_that_one_comes_first() {
    let machine = Machine::new("Darwin", "arm64", &["kupan-v2/v0.3.0"]);
    // The Go client answers `kupan version`.
    machine.program(
        "go/bin/kupan",
        "#!/bin/sh\n[ \"$1\" = version ] && echo \"kupan 0.2.0\"\n",
    );
    let go = machine.root.join("go/bin");
    let path = format!(
        "{}:{}:{}",
        go.display(),
        machine.home().join(".local/bin").display(),
        machine.path
    );
    let run = machine.install(&[("PATH", &path)]).ok();
    let out = run.stdout();
    assert!(
        out.contains(&format!("another kupan first: {}/kupan\n", go.display())),
        "{out}"
    );
    assert!(out.contains("That is the old Go client"), "{out}");
    assert!(
        out.contains(&format!("mv \"{0}/kupan\" \"{0}/kupan-go\"", go.display())),
        "{out}"
    );
    assert!(
        go.join("kupan").is_file(),
        "the script must not touch the other kupan"
    );
}

#[test]
fn it_tells_another_copy_of_this_client_from_the_go_client() {
    let machine = Machine::new("Darwin", "arm64", &["kupan-v2/v0.3.0"]);
    // This client has no `version` subcommand: it exits 1.
    machine.program(
        "cargo/bin/kupan",
        "#!/bin/sh\n[ \"$1\" = --version ] && echo \"kupan 0.1.0\"\n",
    );
    let cargo = machine.root.join("cargo/bin");
    let path = format!("{}:{}", cargo.display(), machine.path);
    let run = machine.install(&[("PATH", &path)]).ok();
    let out = run.stdout();
    assert!(
        out.contains(&format!("another kupan first: {}/kupan\n", cargo.display())),
        "{out}"
    );
    assert!(!out.contains("Go client"), "{out}");
    assert!(out.contains("cargo uninstall kupan"), "{out}");
}

#[test]
fn the_readme_the_script_and_the_mcp_instructions_give_the_same_line() {
    let line = kupan::server::mcp::INSTALL_LINE;
    assert!(include_str!("../README.md").contains(line));
    assert!(include_str!("../install.sh").contains(line));
    assert!(kupan::server::mcp::INSTRUCTIONS.contains(&format!("`{line}`")));
}
