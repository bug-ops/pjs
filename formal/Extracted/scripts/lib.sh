# shellcheck shell=bash
# Shared by the download scripts: reads the pins of tools.toml and picks the SHA-256 tool.
# The caller sets `pkg` and defines `die` before sourcing it.

pin() {
  local value
  value=$(sed -n "s/^$1 = \"\(.*\)\"$/\1/p" "$pkg/tools.toml")
  [[ -n $value ]] || die "tools.toml has no $1"
  echo "$value"
}

if command -v sha256sum >/dev/null; then
  sha=(sha256sum)
else
  sha=(shasum -a 256)
fi
