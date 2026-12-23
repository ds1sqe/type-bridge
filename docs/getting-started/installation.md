# Installation

!!! note "3.0 preview"
    `3.0.0-rc0` is a preview for testing, not for production. Name the exact
    version as below: a command without one installs 2.3.x, which has a
    different API. The
    [release notes](https://github.com/ds1sqe/type-bridge/releases/tag/v3.0.0-rc0)
    list the known limits. To stay on 2.x, pin `type-bridge<3`.

## TypeDB versions

TypeBridge 3.0 supports only **TypeDB 3.16**, starting with `3.16.0-rc0`.
The embedded driver refuses older servers at connect. Newer lines are
untested and unsupported. TypeBridge admits them with one warning per
connection. See [TypeDB integration](../development/typedb.md#server-and-driver-compatibility)
for the tested image and driver.

Upgrading from 2.3.x? Finish the [migration steps](../guide/upgrade-3.0.md#move-to-typedb-316)
before installing 3.0. For earlier releases see the
[2.3 guide](../guide/upgrade-2.3.md) and [changelog](../changelog.md).

## Python

Requirements:

- CPython 3.12–3.14
- TypeDB 3.16 (from 3.16.0-rc0)

```bash
pip install "type-bridge==3.0.0rc0"
```

Or with [uv](https://docs.astral.sh/uv/):

```bash
uv add "type-bridge==3.0.0rc0" "type-bridge-core==3.0.0rc0"
```

Name both packages: older uv versions refuse a prerelease that only a
dependency asks for.

The wheel includes the native runtime. Install the optional direct TypeDB
driver only if your application calls the driver API itself:

```bash
pip install "type-bridge[typedb-driver]==3.0.0rc0"
```

## TypeScript / Node

The Node 18+ package includes prebuilt native modules for Linux glibc
(x64/arm64), macOS (x64/arm64), and Windows (x64/arm64):

```bash
npm install @type-bridge/node@3.0.0-rc0
```

Linux musl and other architectures are not prebuilt. See the
[TypeScript/Node packaging notes](../guide/typescript.md#packaging-note) before
selecting a deployment target.

## Rust

The TypeBridge Rust SDK requires Rust 1.88+ and is distributed through
crates.io:

```toml
[dependencies]
type-bridge = "=3.0.0-rc0"
```

Follow [Rust distribution](../guide/rust.md#distribution) for generated-crate
setup.

## C

TypeBridge 3.0 uses the ABI 3.0 shared runtime. Install the runtime and CLI
from the same product release, then regenerate your C package. C17 and C++17
applications use CMake or pkg-config; application execution does not require
Python or Cargo.

```bash
gh release download v3.0.0-rc0 --repo ds1sqe/type-bridge --pattern 'type-bridge-c*'
```

Follow the [C SDK guide](../guide/c.md) for generation, linking, and the
supported runtime matrix, and [upgrade to 3.0](../guide/upgrade-3.0.md) for
changes from ABI 1.x and the unreleased ABI 2.0.

## CLI and code generation

The `type-bridge` command is installed with the Python package:

```bash
pip install "type-bridge==3.0.0rc0"
type-bridge --help
```

It validates Split-YAML workspaces, creates and applies migrations, and
generates configured Python, TypeScript, Rust, and C projections. Split-YAML
workspace generation is the only active model-generation path. A standalone
CLI archive for Ubuntu 24.04 x86_64 is also published with each release.
With Rust 1.88+ you can build the CLI alone:

```bash
cargo install type-bridge-cli --version 3.0.0-rc0 --locked
```

Generate a client with the CLI of the version you install. A generated client
works only with that version.

## Server container

The standalone staged query server is published separately:

```bash
docker pull ghcr.io/ds1sqe/type-bridge-server:3.0.0-rc0
```

Production deployments should use the immutable digest recorded in the release
notes. Follow the [server container guide](../guide/server-container.md) for
platforms, non-root execution, TLS, configuration, and supply-chain
verification.

## Install the source tree

Use [uv](https://docs.astral.sh/uv/), Python 3.12–3.14 and Rust 1.88+
to build the Python package, native engine and CLI. In a Bash shell, run

```bash
git clone https://github.com/ds1sqe/type-bridge.git
cd type-bridge
uv sync
source .venv/bin/activate
type-bridge --help
```

Continue with the [Python quick start](quickstart.md) in an empty directory
or [run the shop](https://github.com/ds1sqe/type-bridge#run-the-shop-from-source)
from the repository root.

PyO3 0.29 supports the CPython 3.12–3.14 source matrix without a forward-
compatibility override. Published wheels retain the abi3-py312 baseline.

For contributor dependencies and all-language checks, continue with
[Development setup](../development/setup.md).
