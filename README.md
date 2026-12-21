# Litz

[![CI](https://github.com/Litz-Sim/litz/actions/workflows/ci.yml/badge.svg)](https://github.com/Litz-Sim/litz/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/litz.svg)](https://crates.io/crates/litz)
[![docs.rs](https://docs.rs/litz/badge.svg)](https://docs.rs/litz)
[![npm](https://img.shields.io/npm/v/@litz-sim/litz.svg)](https://www.npmjs.com/package/@litz-sim/litz)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](#license)

**Litz is a deterministic electronics and firmware simulator.**

Describe a circuit in `diagram.json`, attach firmware in `litz.toml`, and run the same project from the command line, Rust, or JavaScript/WebAssembly. Litz simulates the MCU, buses, parts, digital nets, analog circuits, radios and displays in one deterministic runtime.

It has two analog backends over the same circuit:

- **MNA** for fast DC, transient, mixed-signal and audio simulation.
- **SPICE** for vendor models and higher-fidelity analyses such as AC, transient, noise and distortion.

Try Litz in the browser at **[editor.litzsim.top](https://editor.litzsim.top)**.

[![Litz Breadboard Editor](docs/_assets/editor-demo.gif)](https://editor.litzsim.top)

## Quick start

The repository includes a complete project that needs no external firmware toolchain:

```sh
cargo install --path crates/litz-cli
litz test examples/blinky
```

You should see the blinky test pass. To stream the simulated serial output:

```sh
litz run examples/blinky
```

To validate the circuit without booting firmware:

```sh
litz check examples/blinky
```

`run` uses simulated time. A firmware that loops forever reaches the time limit and exits with code `42`; that is different from a simulator fault. The [getting started guide](docs/getting-started.md) explains the project files and the first run in detail.

## What Litz simulates

- **MCUs:** ESP32 family, AVR, RP2040, RP2350, STC89C52RC and CH32V003, behind one chip interface.
- **Circuits:** digital nets, power rails, GPIO contention, multi-board wiring and onboard board schematics.
- **Parts:** LEDs, displays, buttons, sensors, storage, motor drivers, relays, audio parts, analog components and bus devices.
- **Buses:** I2C, SPI and UART as simulated transactions connected to the pins and parts in the diagram.
- **Analog:** resistors, capacitors, inductors, diodes, zeners, BJTs, MOSFETs, op-amps, regulators, converters, ADCs, DACs and PWM.
- **Connectivity:** Wi-Fi, TCP/UDP, BLE, IEEE 802.15.4, nRF24L01 and SX1276 models.
- **Observation:** serial output, part state, probes, VCD, scope CSV, sigrok captures, protocol decoders, screenshots, audio WAV and pcap traces.
- **Automation:** assertions in `litz.toml`, YAML scenarios, JSON/JUnit reports, coverage, GDB and CI integration.
- **Extensions:** custom parts and MCU boards as sandboxed WebAssembly components.

## Choose an interface

| You want to… | Use |
|---|---|
| Run or test a circuit from a terminal or CI | [`litz-cli`](crates/litz-cli) |
| Embed the simulator in a Rust application | [`litz-engine`](crates/litz-engine) and [`litz-board`](crates/litz-board) |
| Run it in Node.js or a browser | [`@litz-sim/litz`](js/) |
| Analyze a standalone SPICE deck | `litz spice DECK.cir` |
| Inspect a vendor model library | `litz model LIBRARY.lib` |
| Build a custom simulated part or board | WebAssembly component contracts and [`litz catalog`](docs/parts.md) |
| Use the simulator through an AI tool | [`litz mcp`](docs/mcp.md) |

## Command line

Install the published CLI:

```sh
cargo install litz-cli
```

Or build it from this checkout:

```sh
cargo install --path crates/litz-cli
```

The commands most projects need are:

```sh
litz check PROJECT              # validate diagram.json
litz run PROJECT                # boot firmware and stream serial output
litz test PROJECT               # run assertions from litz.toml
litz test PROJECT --scenario scenario.yaml
litz build PROJECT              # run litz.build.toml
litz spice filter.cir           # run a SPICE deck operating point
litz model vendor.lib           # list models and subcircuits
```

Useful run and test outputs include:

```sh
litz run PROJECT --analog
litz run PROJECT --probe led1:A --scope scope.csv
litz run PROJECT --vcd trace.vcd --wav audio.wav
litz test PROJECT --json --junit report.xml
```

The full command and option reference is in [`docs/cli.md`](docs/cli.md).

## Two analog backends

Both backends start from the circuit that Litz builds from the diagram. They serve different workloads.

### Fast MNA

The `litz-analog` crate provides a deterministic modified nodal analysis solver. The board runtime uses it for:

- DC operating points and per-pin voltage/current reads;
- ADC and DAC coupling, PWM averages and power rails;
- capacitors and inductors with backward-Euler transient steps;
- analog part state such as LEDs, regulators and sensors;
- the 48 kHz audio graph.

Enable it for a CLI run with `--analog`, or in `litz.toml`:

```toml
[sim]
analog = true
```

### SPICE fidelity

The `litz-spice` crate is a pure-Rust SPICE3-compatible engine built on Dune. It supports operating point, AC, transient, DC sweep, pole-zero, noise, sensitivity and distortion analyses. Its front end also handles common PSpice vendor syntax, `.lib` sections, `.subckt` models and encrypted-model diagnostics.

Run a deck independently of a board:

```sh
litz spice filters/rc.cir
litz spice filters/rc.cir --json
litz model vendor/opa1641.lib
```

A board can bind a vendor subcircuit to a catalog part. The fidelity deck is generated from the board's current circuit, so it keeps the same nets, chip drives, sensor values and regulator state:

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

The board API exposes `fidelity_deck`, `fidelity_op`, `fidelity_node_voltage` and `fidelity_ac`. The JavaScript session exposes `fidelityDeck()`, `fidelityOp()`, `fidelityAc()` and `bindVendorModel()`.

See [architecture.md](docs/architecture.md) for the relationship between the two solvers and [formats.md](docs/formats.md) for SPICE part manifests.

## Project format

A Litz project is a directory:

```text
my-project/
├── diagram.json       # parts and connections
├── litz.toml          # firmware image and tests
├── firmware/          # application, bootloader and partition images
├── parts/             # optional project-specific parts
├── boards/            # optional project-specific boards
├── litz.build.toml    # optional firmware build recipe
└── litz.lock          # reproducibility lock file
```

A minimal `litz.toml` looks like this:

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

The file format reference covers `diagram.json`, manifests, firmware images, tests, scenarios, probes and lock files: [`docs/formats.md`](docs/formats.md).

## Rust

`litz-engine` is the embeddable project runner. For a lower-level integration, `litz-board` owns the circuit and `Chip` is the backend boundary.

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

Read the [Rust reference](docs/rust.md) for project execution, probes, custom parts, custom chips and board APIs.

## JavaScript and WebAssembly

Install the package:

```sh
npm install @litz-sim/litz
```

A session runs entirely through the exported WebAssembly module:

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

The session API includes serial, part state, controls, displays, probes, protocol decoders, VCD, audio capture, analog voltage/current reads and SPICE fidelity operations. See the [JavaScript reference](docs/javascript.md) or the package guide in [`js/README.md`](js/README.md).

## Custom parts and boards

Parts and MCU boards can be supplied as WebAssembly components. They run without WASI and communicate through the `litz:part` and `litz:mcu` contracts. Native runs use the sandboxed component host; browser sessions use jco-transpiled modules.

Start with:

```sh
litz catalog new my-part
litz catalog new board my-board
```

Then read [Parts and boards](docs/parts.md), [Writing a chip](docs/chips.md) and the component examples under [`examples/`](examples/).

## Repository guide

| Path | Contents |
|---|---|
| [`crates/`](crates/) | Rust workspace: engine, CLI, board runtime, catalog, chip backends, analog solver, SPICE engine and WebAssembly bindings |
| [`examples/`](examples/) | Complete projects for blinky, buttons, potentiometers, multiple boards, AVR, RP2040, MicroPython, CircuitPython and custom parts |
| [`docs/`](docs/) | User guides and reference documentation |
| [`js/`](js/) | JavaScript package, type declarations, WebAssembly module and tests |
| [`tools/`](tools/) | Firmware and ROM download helpers |
| [`action.yml`](action.yml) | GitHub Actions composite action for running Litz tests in CI |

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

Litz is licensed under Apache-2.0. The ESP32 simulator fork under `vendor/` retains its upstream MIT license. See [`LICENSE`](LICENSE) for the full license text.
