# Litz (CrispStrobe fork)

[![CI](https://github.com/CrispStrobe/litz/actions/workflows/ci.yml/badge.svg)](https://github.com/CrispStrobe/litz/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/litz.svg)](https://crates.io/crates/litz)
[![docs.rs](https://docs.rs/litz/badge.svg)](https://docs.rs/litz)
[![npm](https://img.shields.io/npm/v/@litz-sim/litz.svg)](https://www.npmjs.com/package/@litz-sim/litz)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](#license)
[![Try online](https://img.shields.io/badge/Editor-editor.litzsim.top-10b981.svg)](https://editor.litzsim.top)

> **This is a fork of [Litz-Sim/litz](https://github.com/Litz-Sim/litz).** We use
> it as a second, independent emulator to check compilers and firmware for
> small microcontrollers. See [what differs](#what-this-fork-changes) and
> [how to vendor it](#vendoring). The crates.io, docs.rs, npm and editor links
> on this page lead to upstream's releases, without our changes.

**Litz runs real firmware against a deterministic virtual circuit.**

Describe the board and its wiring in `diagram.json`, name the firmware in `litz.toml`, and run the project from the CLI, Rust, or JavaScript/WebAssembly. Litz simulates the MCU, GPIO, buses, parts, digital nets, analog circuits, radios and displays on one simulated timeline.

For analog work, Litz has two backends over the same circuit:

- **MNA** for fast DC, transient, mixed-signal and audio simulation.
- **SPICE** for vendor models and higher-fidelity analyses such as AC, noise and distortion.

[Open the browser editor](https://editor.litzsim.top) or start with the example below.

[![Litz Breadboard Editor](docs/_assets/editor-demo.gif)](https://editor.litzsim.top)

## What this fork changes

The fork starts from upstream `74233fe`, after 0.17.0. Everything else on this
page is upstream's work.

| Area | Upstream | This fork |
|---|---|---|
| Serial output in JavaScript | `serial.take()` returns text, so bytes that are not UTF-8 are lost | adds `serial.takeBytes()` and `serial.takeBoardBytes()` |
| AVR timers, clock select 6 and 7 | the timer stops | counts the falling or rising edges of `Tn`, also when the firmware drives that pin |
| AVR timers, `FOCnx` strobes | ignored, and read back | change the compare output in the non-PWM modes and read as zero (not on the ATmega32U4's Timer4) |
| ATtiny85 Timer1 and ATmega32U4 Timer4, clock select 15 | the timer stops | divides by 16384 |
| AVR analog comparator | compares logic levels | compares voltages, and can use the ADC multiplexer (`ACME`) |
| Comparator with the 1.1 V reference (`ACBG`) | takes the place of the negative input, as a low level | takes the place of the positive input |
| Comparator interrupt (`ACIS`) and capture (`ACIC`) | interrupts on both edges; no capture | the selected edge; can trigger Timer1's input capture |
| AVR temperature channel | reads an injected voltage or zero | reads the die temperature, 25 °C unless `Machine::set_temperature` changes it |

`crates/litz-avr/tests/analog_and_clocks.rs` and `js/test/session.test.js` have
the tests. [`crates/litz-avr/src/lib.rs`](crates/litz-avr/src/lib.rs) lists what
the AVR model still simplifies.

### Branches

| Branch | Contents |
|---|---|
| `main` | upstream plus our changes; the default |
| `upstream-main` | upstream's `main` as it was when we forked, without our changes |

To take a newer upstream version, fetch it and merge it:

```sh
git remote add upstream https://github.com/Litz-Sim/litz
git fetch upstream
git merge upstream/main
```

Do not push a `v*` tag here: it starts upstream's publishing workflow.

## Vendoring

### Using this fork in another project

Our changes are not on npm or crates.io, so pin a commit of this repository.

**JavaScript.** Build the package, and commit the archive to the other project:

```sh
git clone https://github.com/CrispStrobe/litz && cd litz
git rev-parse HEAD                      # record this commit
rustup target add wasm32-unknown-unknown
cd js
node scripts/build.mjs                  # builds litz_wasm.wasm
npm pack                                # writes litz-sim-litz-VERSION.tgz
sha256sum litz-sim-litz-*.tgz           # record this too
```

```sh
npm install ./vendor/litz-sim-litz-VERSION.tgz
```

The package keeps upstream's name and version number, so
`npm install @litz-sim/litz` would silently replace it with upstream's. Keep the
commit and the checksum beside the archive.

**Rust.** Depend on a commit:

```toml
[dependencies]
litz-avr = { git = "https://github.com/CrispStrobe/litz", rev = "COMMIT" }
```

Keep [`LICENSE`](LICENSE) with a vendored copy, and say that it is modified.

### Code vendored in this repository

`vendor/` comes from upstream Litz, and this fork does not change it. The crates
are path dependencies, not workspace members.

| Directory | Origin | License |
|---|---|---|
| `emu-core`, `esp-periph`, `esp-soc`, `esp32`, `esp32c3`, `esp32c6`, `esp32p4`, `esp32s3`, `esp32s31`, `riscv-rv32`, `xtensa-lx7` | Litz's renamed fork of esp32sim | MIT, and see `esp-periph/LICENSE-ADC` |
| `rustls-pki-types` | [rustls/pki-types](https://github.com/rustls/pki-types) 1.16.0, patched for WebAssembly | MIT or Apache-2.0 |

A `PATCH.md` in a directory describes its local changes. The AVR, 8051 and RP2040
models do not use `vendor/`.

## Quick start

The repository includes a complete project with a small hand-assembled firmware image. It needs no ESP-IDF, AVR or RISC-V toolchain.

```sh
cargo install --path crates/litz-cli
litz test examples/blinky
```

Run the firmware and stream its simulated serial output:

```sh
litz run examples/blinky
```

Validate the circuit without booting the firmware:

```sh
litz check examples/blinky
```

`run` stops at a simulated time limit if the firmware keeps looping. In that case it exits with code `42`; a simulator fault exits with code `1`. See the [getting started guide](docs/getting-started.md) for the project files and the first test.

## Who uses Litz?

- **Firmware developers** test GPIO, buses, peripherals, displays and storage before hardware is available.
- **Circuit developers** connect firmware to LEDs, sensors, power stages, audio paths and analog components.
- **Test and CI engineers** run repeatable assertions and export serial, VCD, scope, pcap, audio and JUnit artifacts.
- **Rust and Web developers** embed the same engine natively or in a browser through WebAssembly.
- **Extension authors** add simulated parts and MCU boards as sandboxed WebAssembly components.

## What it covers

### Firmware and boards

Litz boots application images on supported ESP32, AVR, RP2040, RP2350, STC89C52RC and CH32V003 boards through a common chip interface. A diagram can contain more than one board; each board keeps its own firmware, buses and power state, while wires between boards remain ordinary circuit nets.

### Circuit and analog simulation

The built-in catalog includes passive components, LEDs, displays, buttons, sensors, storage, motor drivers, relays, audio parts, analog devices and bus peripherals. I2C, SPI and UART devices are connected through the same pins that probes observe.

The fast analog path models resistors, capacitors, inductors, diodes, zeners, BJTs, MOSFETs, op-amps, regulators, converters, ADCs, DACs and PWM. It also drives the board's audio graph at 48 kHz.

### Verification and observation

Tests can assert on console output, part state, pin levels and timed scenarios. During a run, Litz can record:

- VCD and scope CSV traces;
- sigrok sessions for PulseView;
- UART, I2C and SPI decodes;
- display screenshots;
- mono or stereo 48 kHz WAV audio;
- Wi-Fi, Ethernet and radio pcap captures;
- instruction coverage and GDB debug sessions.

## Choosing the analog backend

| Need | Backend or command |
|---|---|
| Run firmware with analog feedback | `litz run PROJECT --analog` or `[sim] analog = true` |
| Read ADC/DAC, GPIO voltage, regulator or audio behavior | Fast MNA (`litz-analog`) |
| Run a standalone SPICE deck | `litz spice DECK.cir` |
| Inspect a vendor library | `litz model LIBRARY.lib` |
| Use a vendor `.subckt` inside a board | SPICE part manifest and the board fidelity deck |
| Export the current board as SPICE | `Board::fidelity_deck()` or `session.fidelityDeck()` |

### Fast MNA

`litz-analog` is the repeated-solve path used by the board runtime. It provides deterministic DC operating points and backward-Euler transient steps for reactive components. The runtime uses it for analog pin reads, ADC and DAC coupling, PWM averages, regulator behavior, audio capture and analog part state.

Enable it for one run:

```sh
litz run examples/pot --analog
```

Or in `litz.toml`:

```toml
[sim]
analog = true
```

### SPICE fidelity

`litz-spice` is a pure-Rust SPICE3-compatible engine built on Dune. It supports operating point, AC, transient, DC sweep, pole-zero, noise, sensitivity and distortion analyses. Its front end normalizes common PSpice syntax, reads `.lib` sections and `.subckt` definitions, and reports encrypted vendor blocks with their source line.

Run a deck without a Litz board:

```sh
litz spice filters/rc.cir
litz spice filters/rc.cir --json
litz model vendor/opa1641.lib
```

A board fidelity deck starts from the circuit already built for Litz. It keeps the current net names, chip drives, sensor values, PWM averages and regulator state. A vendor subcircuit can replace a part's built-in model:

```toml
[simulation]
backend = "spice"
library = "OPA1641.lib"
subcircuit = "OPA1641"

[simulation.mapping]
INP = "IN+"
INM = "IN-"
VCC = "V+"
VEE = "V-"
OUT = "OUT"
```

The Rust board API exposes `fidelity_deck`, `fidelity_op`, `fidelity_node_voltage` and `fidelity_ac`. The JavaScript session exposes `fidelityDeck()`, `fidelityOp()`, `fidelityAc()` and `bindVendorModel()`.

See [Architecture](docs/architecture.md) for how the two solvers relate and [File formats](docs/formats.md) for SPICE manifests.

## Common workflows

### Run a firmware project

```sh
litz run PROJECT
```

The runner boots every development board in the diagram and streams the merged serial output. Add `--analog`, `--vcd`, `--probe`, `--scope`, `--wav`, `--screenshot` or `--gdb` when you need more visibility.

### Test a circuit in CI

```sh
litz test PROJECT
litz test PROJECT --json --junit report.xml
litz test PROJECT --scenario scenario.yaml
```

Assertions live in `litz.toml`. A scenario can drive serial input, buttons, controls, touch and timed pin expectations. The same command works locally and in CI; `action.yml` provides a GitHub Actions wrapper.

### Build firmware as part of a test

Put ordered shell steps in `litz.build.toml`, then run:

```sh
litz build PROJECT
litz test PROJECT --build
```

The build recipe is documented in [Building firmware](docs/build.md).

### Use the JavaScript package

```sh
npm install @litz-sim/litz
```

```js
import { readFile } from "node:fs/promises";
import { loadLitz } from "@litz-sim/litz";

const litz = await loadLitz();
const session = litz.createSession({
  diagram: await readFile("diagram.json", "utf8"),
  app: new Uint8Array(await readFile("firmware.bin")),
});

session.advance(500);                 // simulated milliseconds
process.stdout.write(session.serial.take());
session.close();
```

The session also exposes parts, controls, displays, probes, protocol decoders, VCD, audio capture, analog voltage/current reads and SPICE fidelity operations. See the [JavaScript reference](docs/javascript.md) and [`js/README.md`](js/README.md).

### Add a custom part or board

Create a starter manifest with the CLI:

```sh
litz catalog new my-part
litz catalog new board my-board
```

Custom parts and MCU boards are sandboxed WebAssembly components using the `litz:part` and `litz:mcu` contracts. Read [Parts and boards](docs/parts.md), [Writing a chip](docs/chips.md) and the component examples under [`examples/`](examples/).

## Project structure

A project is a directory with a circuit, a run manifest and optional firmware or catalog files:

```text
my-project/
├── diagram.json       # parts and connections
├── litz.toml          # firmware image and test assertions
├── firmware/          # application, bootloader and partition images
├── parts/             # optional project-specific parts
├── boards/            # optional project-specific boards
├── litz.build.toml    # optional firmware build recipe
└── litz.lock          # reproducibility lock file
```

Minimal `litz.toml`:

```toml
[project]
diagram = "diagram.json"

[sim]
firmware = "firmware/blinky.bin"
flash_size = "4MB"

[[test]]
name = "the LED is on"
timeout = "2s"
expect = "litz: blinky"
expect_state = "led1:on"
```

The complete format is documented in [`docs/formats.md`](docs/formats.md).

## Integrate Litz

### CLI

The CLI is the best starting point for local runs and CI:

```sh
cargo install litz-cli
```

Main commands are `run`, `test`, `check`, `build`, `catalog`, `spice`, `model`, `board check`, `editor`, `serve` and `mcp`. See the [CLI reference](docs/cli.md) for every option and exit code.

### Rust

`litz-engine` is the embeddable project runner. `litz-board` provides the lower-level circuit runtime and chip boundary.

```sh
cargo add litz-engine
```

```rust
use litz_engine::machine::{boot, BootOptions, Images};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let diagram = std::fs::read_to_string("diagram.json")?;
    let app = std::fs::read("firmware.bin")?;
    let mut session = boot(
        &diagram,
        Images { rom: &[], bootloader: &[], partition_table: &[], app: &app },
        &BootOptions::default(),
    )?;

    session.chip.run(100_000);
    print!("{}", String::from_utf8_lossy(&session.chip.take_console()));
    Ok(())
}
```

See the [Rust reference](docs/rust.md) for probes, project execution, custom parts, custom chips and board APIs.

### JavaScript / WebAssembly

The npm package contains the browser-capable WebAssembly engine and a small JavaScript wrapper. It has no DOM dependency and advances only when the host calls `run` or `advance`.

See [`js/README.md`](js/README.md) for the session API, firmware image options and jco-based custom components.

### MCP

`litz mcp` serves the Model Context Protocol over stdio. The [MCP guide](docs/mcp.md) describes the tools and project operations it exposes.

## What Litz is not

Litz is a deterministic system simulator, not a real-time hardware benchmark. Its analog models describe the components and analyses implemented by the catalog and SPICE engine; they do not replace a full transistor-level IC simulator or guarantee that an unmodelled part behaves like its physical counterpart.

Encrypted vendor SPICE libraries cannot be read by an open simulator. Litz reports the encrypted block and line instead of pretending to load it; use a plain-text model when one is available.

## Examples

The [`examples/`](examples/) directory contains projects for:

- GPIO and serial basics: `blinky`, `button`, `echo`, `pot`;
- multiple boards and custom WebAssembly parts: `two-boards`, `rv32`, `sn76489`, `ym2610`;
- AVR and Raspberry Pi Pico firmware: `uno-blink`, `pico-blink`, `pico-c-i2c`;
- MicroPython and CircuitPython: `micropython-*`, `mp-*`, `circuitpython`;
- Wi-Fi, analog and sensor workflows.

Run the examples with `litz test examples/NAME` after installing the CLI. The full list and prerequisites are in [`examples/README.md`](examples/README.md).

## Documentation

- [Getting started](docs/getting-started.md)
- [CLI reference](docs/cli.md)
- [Rust reference](docs/rust.md)
- [JavaScript reference](docs/javascript.md)
- [Architecture](docs/architecture.md)
- [File formats](docs/formats.md)
- [Parts and boards](docs/parts.md)
- [Writing a chip](docs/chips.md)
- [Building firmware](docs/build.md)
- [Debugging](docs/debugging.md)
- [MCP server](docs/mcp.md)
- [Examples](examples/README.md)
- [Changelog](CHANGELOG.md)
- [Contributing](CONTRIBUTING.md)
- [Security policy](SECURITY.md)

## License

Litz is licensed under Apache-2.0. This fork's changes have the same license. The ESP32 simulator fork under `vendor/` retains its upstream MIT license. See [`LICENSE`](LICENSE) for the full license text.
