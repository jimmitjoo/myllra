#!/bin/sh
# Installs kupan, the command line of Kupan's small core, from a release of srcfl/kupan. It picks
# the file for this machine, checks its SHA-256 sum and puts it at ~/.local/bin/kupan. It changes
# nothing else. The repository is private, so the files come through gh, GitHub's command line,
# signed in as someone who may read it:
#
#   gh api repos/srcfl/kupan/contents/v2/install.sh -H "Accept: application/vnd.github.raw" | sh
#
# KUPAN_VERSION picks a release, such as 0.1.0; without it, the newest. KUPAN_INSTALL_DIR picks
# another folder. README.md, "Install", gives the same steps by hand, and tests/install_script.rs
# tests this file.
set -eu

repo=srcfl/kupan
# The tags of this client's releases. The old Go client's are kupan/v*.
prefix=kupan-v2/v
team_url=https://kupan.launch.sourceful.dev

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
    dir=${KUPAN_INSTALL_DIR:-$HOME/.local/bin}

    command -v gh >/dev/null 2>&1 ||
        fail "this needs gh, GitHub's command line (https://cli.github.com), signed in with \"gh auth login\" as someone who may read $repo"

    # The file names end in the Rust target, as .github/workflows/release-v2.yml builds them.
    case $(uname -s) in
        Darwin) os=apple-darwin ;;
        Linux) os=unknown-linux-musl ;;
        *) fail "there is no kupan for $(uname -s); build it from a checkout with \"cargo install --path v2 --locked\"" ;;
    esac
    case $(uname -m) in
        arm64 | aarch64) arch=aarch64 ;;
        x86_64 | amd64) arch=x86_64 ;;
        *) fail "there is no kupan for $(uname -m); build it from a checkout with \"cargo install --path v2 --locked\"" ;;
    esac

    if [ -n "${KUPAN_VERSION:-}" ]; then
        tag=$prefix${KUPAN_VERSION#v}
    else
        # gh lists the newest release first. The Go client's releases are in the same list.
        tags=$(gh release list --repo "$repo" --limit 100 --exclude-drafts --exclude-pre-releases \
            --json tagName --jq '.[].tagName') ||
            fail "could not list the releases of $repo; \"gh auth status\" says whether gh is signed in"
        tag=$(printf '%s\n' "$tags" | grep "^$prefix" | head -n 1)
        [ -n "$tag" ] || fail "$repo has no release of this kupan yet (no tag $prefix*)"
    fi
    version=${tag#"$prefix"}
    file=kupan-$version-$arch-$os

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

    # Under a new name first, then moved into place: a kupan that is running keeps the old file.
    mkdir -p "$dir"
    cp "$tmp/$file" "$dir/kupan.new"
    chmod 0755 "$dir/kupan.new"
    mv -f "$dir/kupan.new" "$dir/kupan"

    said=$("$dir/kupan" --version </dev/null) ||
        fail "$dir/kupan is in place but does not run on this machine"
    echo "Installed $said at $dir/kupan, from the release $tag."

    # The shell runs the first kupan on PATH, and that may be another one.
    first=$(command -v kupan 2>/dev/null || true)
    if [ -z "$first" ]; then
        echo
        echo "$dir is not on your PATH, so your shell does not find kupan yet. Add this line to"
        echo "~/.zshrc or ~/.bashrc and open a new shell:"
        echo "  export PATH=\"$dir:\$PATH\""
    elif [ "$(resolved "$first")" != "$(resolved "$dir/kupan")" ]; then
        echo
        # Only the old Go client has a "version" subcommand; this kupan answers --version alone.
        if "$first" version >/dev/null 2>&1 </dev/null; then
            echo "Your shell finds another kupan first: $first"
            echo "That is the old Go client, which talks to kupan.app and not to $team_url."
            echo "If you still use it, give it another name:"
            echo "  mv \"$first\" \"$first-go\""
            echo "If you do not, delete it:"
            echo "  rm \"$first\""
        else
            echo "Your shell finds another kupan first: $first"
            echo "Delete that one (\"cargo uninstall kupan\" if cargo put it there), or put $dir"
            echo "before its folder on your PATH."
        fi
    fi

    config=${KUPAN_CONFIG:-${XDG_CONFIG_HOME:-$HOME/.config}/kupan/config.toml}
    if [ ! -e "$config" ]; then
        echo
        echo "To sign in, copy your key from 1Password and pipe it to kupan login. On a Mac:"
        echo "  pbpaste | kupan login --url $team_url"
    fi
}

main
