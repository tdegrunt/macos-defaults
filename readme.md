# macos-defaults

`macos-defaults` is a friendly, read-only view of macOS preferences and a way to compare a
Mac against a snapshot from a clean macOS installation.

## Install

```sh
cargo install --path .
```

This installs the `macos-defaults` binary in Cargo's bin directory (normally `~/.cargo/bin`).

## Usage

```sh
macos-defaults domains                 # all installed preference domains
macos-defaults Dock list               # every value in one domain
macos-defaults com.apple.finder list   # domain identifiers work too

# Run this on a clean installation:
macos-defaults snapshot baseline.plist

# Copy baseline.plist to another Mac, then compare it:
macos-defaults list --baseline baseline.plist
# Equivalent explicit form:
macos-defaults compare baseline.plist
```

Without a path, `macos-defaults snapshot` and `macos-defaults list` use
`~/Library/Application Support/macos-defaults/baseline.plist`.

Snapshots preserve plist value types. Comparisons include added, changed, and
removed keys from the friendly preference catalog. Raw domain listings still
show every key. This distinction matters because defaults databases also hold
volatile timestamps, telemetry, caches, and window state; counting those as
customizations would make two consecutive comparisons differ.

The preference catalog is maintained in `catalog.toml` and embedded into the
binary at compile time. Entries and value kinds are validated when loaded. macOS
preference keys are undocumented in many cases and change between releases, so
a captured baseline should be made on the same macOS release as the machines
being compared.

The curated entries are based on the documented commands at
[macos-defaults.com](https://macos-defaults.com/) and its open-source command
catalog. That catalog is explicitly incomplete; raw domain listings remain
available for inspecting settings it does not yet cover.

https://github.com/mathiasbynens/dotfiles/blob/c886e139233320e29fd882960ba3dd388d57afd7/.macos
https://www.acheron.fail/snippets/defaults.html
https://github.com/SixArm/macos-defaults/blob/main/macos-defaults
https://macos-defaults.com