#!/bin/sh
# Installs myller, the command line of Myller's small core, from a release of srcfl/myller. It picks
# the file for this machine, checks its SHA-256 sum and puts it at ~/.local/bin/myller. It changes
# nothing else. The repository is private, so the files come through gh, GitHub's command line,
# signed in as someone who may read it:
#
#   gh api repos/srcfl/myller/contents/install.sh -H "Accept: application/vnd.github.raw" | sh
#
# MYLLER_VERSION picks a release, such as 0.1.0; without it, the newest. MYLLER_INSTALL_DIR picks
# another folder. README.md, "Install", gives the same steps by hand, and tests/install_script.rs
# tests this file.
set -eu

repo=srcfl/myller
# Releases are tagged v<version>, such as v0.1.0.
prefix=v
team_url=https://myller.launch.sourceful.dev

fail() {
    echo "install: $*" >&2
    exit 1
}

# A path with its folder resolved, so two spellings of one place compare equal.
resolved() {
    echo "$(cd "$(dirname "$1")" && pwd -P)/$(basename "$1")"
}

# Everything runs from this function, called on the last line: a script that arrives cut short
# through the pipe then does nothing, instead of half the work.
main() {
    dir=${MYLLER_INSTALL_DIR:-$HOME/.local/bin}

    command -v gh >/dev/null 2>&1 ||
        fail "this needs gh, GitHub's command line (https://cli.github.com), signed in with \"gh auth login\" as someone who may read $repo"

    # The file names end in the Rust target, as .github/workflows/release.yml builds them.
    case $(uname -s) in
        Darwin) os=apple-darwin ;;
        Linux) os=unknown-linux-musl ;;
        *) fail "there is no myller for $(uname -s); build it from a checkout with \"cargo install --path . --locked\"" ;;
    esac
    case $(uname -m) in
        arm64 | aarch64) arch=aarch64 ;;
        x86_64 | amd64) arch=x86_64 ;;
        *) fail "there is no myller for $(uname -m); build it from a checkout with \"cargo install --path . --locked\"" ;;
    esac

    if [ -n "${MYLLER_VERSION:-}" ]; then
        tag=$prefix${MYLLER_VERSION#v}
    else
        # gh lists the newest release first.
        tags=$(gh release list --repo "$repo" --limit 100 --exclude-drafts --exclude-pre-releases \
            --json tagName --jq '.[].tagName') ||
            fail "could not list the releases of $repo; \"gh auth status\" says whether gh is signed in"
        tag=$(printf '%s\n' "$tags" | grep "^$prefix" | head -n 1)
        [ -n "$tag" ] || fail "$repo has no release of this myller yet (no tag $prefix*)"
    fi
    version=${tag#"$prefix"}
    file=myller-$version-$arch-$os

    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT

    gh release download "$tag" --repo "$repo" --dir "$tmp" --pattern "$file" --pattern SHA256SUMS ||
        fail "could not fetch $file and SHA256SUMS from the release $tag of $repo"

    want=$(awk -v file="$file" '$2 == file { print $1 }' "$tmp/SHA256SUMS")
    [ -n "$want" ] || fail "SHA256SUMS of the release $tag does not list $file; nothing was installed"
    if command -v sha256sum >/dev/null 2>&1; then
        got=$(sha256sum "$tmp/$file")
    else
        got=$(shasum -a 256 "$tmp/$file")
    fi
    got=${got%% *}
    [ "$got" = "$want" ] ||
        fail "$file does not have the SHA-256 sum that SHA256SUMS gives it; nothing was installed"

    # Under a new name first, then moved into place: a myller that is running keeps the old file.
    mkdir -p "$dir"
    cp "$tmp/$file" "$dir/myller.new"
    chmod 0755 "$dir/myller.new"
    mv -f "$dir/myller.new" "$dir/myller"

    said=$("$dir/myller" --version </dev/null) ||
        fail "$dir/myller is in place but does not run on this machine"
    echo "Installed $said at $dir/myller, from the release $tag."

    # The shell runs the first myller on PATH, and that may be another one.
    first=$(command -v myller 2>/dev/null || true)
    if [ -z "$first" ]; then
        echo
        echo "$dir is not on your PATH, so your shell does not find myller yet. Add this line to"
        echo "~/.zshrc or ~/.bashrc and open a new shell:"
        echo "  export PATH=\"$dir:\$PATH\""
    elif [ "$(resolved "$first")" != "$(resolved "$dir/myller")" ]; then
        echo
        echo "Your shell finds another myller first: $first"
        echo "Delete that one (\"cargo uninstall myller\" if cargo put it there), or put $dir"
        echo "before its folder on your PATH."
    fi

    config=${MYLLER_CONFIG:-${XDG_CONFIG_HOME:-$HOME/.config}/myller/config.toml}
    if [ ! -e "$config" ]; then
        echo
        echo "To sign in, copy your key from 1Password and pipe it to myller login. On a Mac:"
        echo "  pbpaste | myller login --url $team_url"
    fi
}

main
