#!/bin/sh
# Install errfix-rs: build (or fetch) the Rust `errfix` binary into ~/.local/bin, install the
# OG Lobotomy Labs plugin `errfix` (slash /errors, dashboard routes + page, native desktop half), and
# the engineering/errfix skill. Safe to run again; never touches secrets.
#
# PREFIX overrides ~/.local; LOBOTOMY_HOME overrides ~/.lobotomy; ERRFIX_SKILLS_DIR overrides
# ~/.agents/skills/engineering; ERRFIX_DESKTOP_PLUGINS overrides ~/.lobotomy/desktop-plugins.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
prefix=${PREFIX:-$HOME/.local}
lobotomy_home=${LOBOTOMY_HOME:-$HOME/.lobotomy}
skills_dir=${ERRFIX_SKILLS_DIR:-$HOME/.agents/skills/engineering}
desktop_dir=${ERRFIX_DESKTOP_PLUGINS:-$lobotomy_home/desktop-plugins}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$here/Cargo.toml" | head -n 1)

prebuilt() {
  [ "$(uname -s)-$(uname -m)" = Linux-x86_64 ] || {
    echo "no prebuilt binary for $(uname -sm): install Rust (rustup.rs) and run again" >&2
    exit 1
  }
  command -v curl >/dev/null || { echo "missing: curl (or install Rust to build instead)" >&2; exit 1; }
  url="https://github.com/Lobotomy-Labs/errfix-rs/releases/download/v$version"
  dir=$(mktemp -d)
  trap 'rm -rf "$dir"' EXIT
  curl -fsSL -o "$dir/errfix-x86_64-linux" "$url/errfix-v$version-x86_64-linux"
  curl -fsSL -o "$dir/SHA256SUMS.txt" "$url/SHA256SUMS.txt"
  (cd "$dir" && grep ' errfix-v.*-x86_64-linux$' SHA256SUMS.txt | sha256sum -c -) >/dev/null || {
    echo "checksum mismatch: not installing" >&2
    exit 1
  }
  chmod 755 "$dir/errfix-x86_64-linux"
  bin="$dir/errfix-x86_64-linux"
}

if command -v cargo >/dev/null 2>&1; then
  if cargo build --release --locked --manifest-path "$here/Cargo.toml" --bin errfix; then
    bin="$here/target/release/errfix"
  elif [ "$(uname -s)-$(uname -m)" = Linux-x86_64 ] && command -v curl >/dev/null; then
    echo "the build failed: using the prebuilt binary of this version instead" >&2
    prebuilt
  else
    exit 1
  fi
else
  prebuilt
fi

echo "== install binary"
mkdir -p "$prefix/bin"
cp "$bin" "$prefix/bin/errfix.new"
chmod 755 "$prefix/bin/errfix.new"
mv -f "$prefix/bin/errfix.new" "$prefix/bin/errfix"
echo "   $prefix/bin/errfix ($version)"

echo "== install Lobotomy Labs plugin"
plugin_dst="$lobotomy_home/plugins/errfix"
mkdir -p "$plugin_dst/dashboard/dist" "$plugin_dst/desktop"
cp "$here/plugin/plugin.yaml" "$plugin_dst/"
cp "$here/plugin/__init__.py" "$plugin_dst/"
cp "$here/plugin/errfix.py" "$plugin_dst/"
cp "$here/plugin/dashboard/plugin_api.py" "$plugin_dst/dashboard/"
cp "$here/plugin/dashboard/manifest.json" "$plugin_dst/dashboard/"
cp "$here/plugin/dashboard/dist/index.js" "$plugin_dst/dashboard/dist/"
cp "$here/plugin/desktop/plugin.js" "$plugin_dst/desktop/"
echo "   $plugin_dst"

echo "== install native desktop half"
mkdir -p "$desktop_dir/errfix"
cp "$here/plugin/desktop/plugin.js" "$desktop_dir/errfix/plugin.js"
echo "   $desktop_dir/errfix/plugin.js"

echo "== install skill"
mkdir -p "$skills_dir/errfix"
cp "$here/skills/errfix/SKILL.md" "$skills_dir/errfix/SKILL.md"
echo "   $skills_dir/errfix/SKILL.md"

if command -v lobotomy >/dev/null 2>&1; then
  lobotomy plugins enable errfix >/dev/null 2>&1 || true
fi

echo
echo "errfix installed."
echo "  Binary:  $prefix/bin/errfix ($("$prefix/bin/errfix" --version 2>/dev/null || echo "version unknown"))"
echo "  Store:   ~/.local/share/errfix/reports.json (created by: errfix scan)"
echo "  Jobs:    ~/.local/share/errfix/jobs.json + jobs/<id>/"
echo
echo "Next: errfix scan && errfix fix --dry-run <id> · slash /errors · dashboard /errors"
