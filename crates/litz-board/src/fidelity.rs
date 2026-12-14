//! A full SPICE view of the board's analog circuit.
//!
//! [`analog`](crate::analog) solves the board with the small, fast MNA
//! solver. That solver is the right choice for the 48 kHz audio graph
//! and for the per-pin DC reads a run makes. This module is the other
//! view: it translates the same circuit into a SPICE deck and runs it
//! through `litz-spice` (Dune), which brings the vendor device models
//! and the analyses the small solver does not implement.
//!
//! The translation is deliberately one-way and read-only. It takes the
//! [`analog::Circuit`] the board already built, so every part mapping,
//! sensor position, regulator fold and chip drive is exactly the one
//! the fast solver used; nothing is recomputed from the diagram.
//! Elements owned by a part bound to a vendor model are left out and
//! replaced by an `X` card, so a vendor subcircuit and the built-in
//! model never both drive the same pins.
//!
//! The same deck is the fallback for a board past the dense solver's node
//! cap: [`crate::Board::analog_solve`] runs its operating point and
//! [`analog_solution`] maps the result back onto nets, pins and GPIOs, so a
//! large board reads voltages, currents and LED state instead of failing.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use litz_analog::{DiodeModel, Element, THERMAL_VOLTAGE};
use litz_spice::{Ac, AcSweep, Error, Solution, SpiceDeck, VendorRegistry};

use crate::analog::{AnalogConfig, AnalogSolution, Circuit};
use crate::flatten::{Endpoint, Engine, FlatBoard};

/// A deck built from the board's current circuit.
pub struct FidelityDeck {
    /// The normalized deck text, for export or inspection.
    pub text: String,
    /// The deck, ready to run.
    pub deck: SpiceDeck,
    /// Deck node name by flat net, when the net is solved.
    net_nodes: Vec<Option<String>>,
    /// Independent voltage sources as `(flat net, element index)`, so an
    /// AC run can drive one of them without touching the rest.
    sources: Vec<(u16, usize)>,
    /// Parts whose built-in elements the deck left out in favour of a
    /// vendor subcircuit.
    replaced: BTreeSet<u16>,
}

impl std::fmt::Debug for FidelityDeck {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FidelityDeck")
            .field("deck", &self.deck)
            .field("nets", &self.net_nodes.len())
            .finish()
    }
}

impl FidelityDeck {
    /// Voltage on a flat net in a solution.
    pub fn node_voltage(&self, solution: &Solution, net: u16) -> Option<f64> {
        let node = self.net_nodes.get(net as usize)?.as_ref()?;
        let column = solution.column(&format!("v({node})"))?;
        column.first().copied()
    }

    /// Voltage on a named pin of a part in a solution.
    pub fn pin_voltage(
        &self,
        flat: &FlatBoard,
        solution: &Solution,
        part: &str,
        pin: &str,
    ) -> Option<f64> {
        let index = flat
            .parts
            .iter()
            .position(|candidate| candidate.id == part)? as u16;
        let pin = flat.parts[index as usize]
            .pins
            .iter()
            .position(|name| name == pin)? as u16;
        let net = *flat
            .endpoint_net
            .get(&Endpoint::Part { part: index, pin })?;
        self.node_voltage(solution, net)
    }

    /// The magnitude of a flat net's voltage at every AC point.
    pub fn ac_magnitudes(&self, solution: &Solution, net: u16) -> Option<Vec<f64>> {
        let node = self.net_nodes.get(net as usize)?.as_ref()?;
        Some(
            solution
                .column_complex(&format!("v({node})"))?
                .iter()
                .map(|value| value.norm())
                .collect(),
        )
    }

    /// The deck node name for a flat net, when the net is solved.
    pub fn node_name(&self, net: u16) -> Option<&str> {
        self.net_nodes.get(net as usize)?.as_deref()
    }

    /// Whether a part's built-in model was replaced by a vendor
    /// subcircuit, so its element current is not the deck's answer.
    pub(crate) fn replaces(&self, part: u16) -> bool {
        self.replaced.contains(&part)
    }

    /// The number of flat nets the deck covers.
    pub fn net_count(&self) -> usize {
        self.net_nodes.len()
    }

    /// Run an AC sweep with a 1 V stimulus on `net`.
    ///
    /// The board circuit is biased at its operating point, so only the
    /// source that holds `net` gets the AC amplitude; the other supplies
    /// stay at AC ground, which is what a bench sweep expects.
    pub fn ac_at(
        &self,
        net: u16,
        sweep: AcSweep,
        points: usize,
        start_hz: f64,
        stop_hz: f64,
    ) -> Result<Ac, Error> {
        let index = self
            .sources
            .iter()
            .find(|(candidate, _)| *candidate == net)
            .map(|(_, index)| *index)
            .ok_or_else(|| Error::Simulation(format!("no voltage source drives net {net}")))?;
        let mut text = self.text.clone();
        let needle = format!("\nV{index} ");
        let found = text.find(&needle).ok_or_else(|| {
            Error::Simulation(format!("the deck has no source card for net {net}"))
        })?;
        let line_end = text[found + 1..]
            .find('\n')
            .map(|offset| found + 1 + offset)
            .unwrap_or(text.len());
        text.insert_str(line_end, " AC 1");
        let deck = SpiceDeck::from_text("litz-fidelity-ac.cir", &text)?;
        deck.ac(sweep, points, start_hz, stop_hz)
    }

    /// Run a transient analysis of the circuit as built. Sources are
    /// constant, so this is the settling response from the zero state
    /// (`uic = true`) or from the operating point.
    pub fn tran(
        &self,
        tstep: f64,
        tstop: f64,
        tstart: f64,
        tmax: Option<f64>,
        uic: bool,
    ) -> Result<litz_spice::Tran, Error> {
        self.deck.tran(tstep, tstop, tstart, tmax, uic)
    }

    /// Run a BOM-tolerance Monte Carlo DC operating point sweep on `net`.
    ///
    /// Every passive `R*`, `C*`, and `L*` card in the deck is perturbed per
    /// run with a truncated Gaussian multiplier (`±3σ` clamped, `sigma =
    /// tolerance_pct / 100.0 / 3.0`, or uniform if `gaussian == false`) using
    /// a deterministic SplitMix64 PRNG seeded by `seed`.
    pub fn monte_carlo_op(
        &self,
        net: u16,
        runs: usize,
        tolerance_pct: f64,
        seed: u64,
        gaussian: bool,
    ) -> Result<MonteCarloReport, Error> {
        if runs == 0 || runs > 2000 {
            return Err(Error::Simulation(format!(
                "monte_carlo_op runs={runs} must be in 1..=2000"
            )));
        }
        if !tolerance_pct.is_finite() || tolerance_pct < 0.0 || tolerance_pct > 100.0 {
            return Err(Error::Simulation(format!(
                "monte_carlo_op tolerance_pct={tolerance_pct} must be in 0..=100"
            )));
        }
        let baseline_op = self.deck.op()?;
        let baseline = self.node_voltage(&baseline_op.solution, net).ok_or_else(|| {
            Error::Simulation(format!("net {net} is not present in baseline OP solution"))
        })?;

        let frac = tolerance_pct / 100.0;
        let mut rng = SplitMix64::new(seed);
        let mut samples = Vec::with_capacity(runs);

        for run_idx in 0..runs {
            let perturbed = perturb_passive_cards(&self.text, frac, gaussian, &mut rng);
            let deck = SpiceDeck::from_text("litz-mc.cir", &perturbed)?;
            let op = deck.op()?;
            let v = self.node_voltage(&op.solution, net).ok_or_else(|| {
                Error::Simulation(format!(
                    "net {net} missing in Monte Carlo run {run_idx}"
                ))
            })?;
            samples.push(v);
        }

        Ok(MonteCarloReport::from_samples(baseline, samples))
    }
}

/// Summary statistics and raw samples from a SPICE Monte Carlo sweep.
#[derive(Clone, Debug, PartialEq)]
pub struct MonteCarloReport {
    pub runs: usize,
    pub baseline: f64,
    pub min: f64,
    pub max: f64,
    pub mean: f64,
    pub std_dev: f64,
    pub p5: f64,
    pub p95: f64,
    pub samples: Vec<f64>,
}

impl MonteCarloReport {
    pub fn from_samples(baseline: f64, samples: Vec<f64>) -> Self {
        let runs = samples.len();
        if runs == 0 {
            return Self {
                runs: 0,
                baseline,
                min: baseline,
                max: baseline,
                mean: baseline,
                std_dev: 0.0,
                p5: baseline,
                p95: baseline,
                samples,
            };
        }
        let mut sorted = samples.clone();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let min = sorted[0];
        let max = sorted[runs - 1];
        let mean = samples.iter().sum::<f64>() / runs as f64;
        let var = samples
            .iter()
            .map(|&v| {
                let d = v - mean;
                d * d
            })
            .sum::<f64>()
            / runs as f64;
        let std_dev = var.sqrt();
        let p5 = percentile_sorted(&sorted, 0.05);
        let p95 = percentile_sorted(&sorted, 0.95);
        Self {
            runs,
            baseline,
            min,
            max,
            mean,
            std_dev,
            p5,
            p95,
            samples,
        }
    }
}

fn percentile_sorted(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    if sorted.len() == 1 {
        return sorted[0];
    }
    let idx = p.clamp(0.0, 1.0) * (sorted.len() - 1) as f64;
    let lo = idx.floor() as usize;
    let hi = idx.ceil() as usize;
    let frac = idx - lo as f64;
    sorted[lo] * (1.0 - frac) + sorted[hi] * frac
}

struct SplitMix64(u64);

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn next_f64(&mut self) -> f64 {
        let bits = (self.next_u64() >> 11).max(1);
        bits as f64 / ((1u64 << 53) as f64)
    }

    fn next_normal(&mut self) -> f64 {
        let u1 = self.next_f64().clamp(1e-12, 1.0);
        let u2 = self.next_f64();
        (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos()
    }
}

fn perturb_passive_cards(
    text: &str,
    frac: f64,
    gaussian: bool,
    rng: &mut SplitMix64,
) -> String {
    if frac <= 0.0 {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len() + 64);
    for (idx, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        let first = trimmed.chars().next();
        if idx > 0
            && matches!(first, Some('R' | 'r' | 'C' | 'c' | 'L' | 'l'))
            && !trimmed.starts_with('.')
        {
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            if parts.len() >= 4
                && let Some(val) = parse_spice_value(parts[3])
            {
                let delta = if gaussian {
                    (rng.next_normal() / 3.0).clamp(-1.0, 1.0) * frac
                } else {
                    (rng.next_f64() * 2.0 - 1.0) * frac
                };
                let new_val = (val * (1.0 + delta)).max(1e-18);
                out.push_str(parts[0]);
                out.push(' ');
                out.push_str(parts[1]);
                out.push(' ');
                out.push_str(parts[2]);
                out.push(' ');
                out.push_str(&format_value(new_val));
                for extra in &parts[4..] {
                    out.push(' ');
                    out.push_str(extra);
                }
                out.push('\n');
                continue;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn parse_spice_value(token: &str) -> Option<f64> {
    let s = token.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(v) = s.parse::<f64>() {
        return Some(v);
    }
    let lower = s.to_ascii_lowercase();
    let suffixes = [
        ("meg", 1e6),
        ("t", 1e12),
        ("g", 1e9),
        ("k", 1e3),
        ("m", 1e-3),
        ("u", 1e-6),
        ("n", 1e-9),
        ("p", 1e-12),
        ("f", 1e-15),
    ];
    for (suf, scale) in suffixes {
        if let Some(num) = lower.strip_suffix(suf)
            && let Ok(v) = num.parse::<f64>()
        {
            return Some(v * scale);
        }
    }
    None
}

/// Build a fidelity deck from the circuit the board solved.
///
/// `vendor` replaces the built-in model of any part it names. A part
/// pin with no net, or a vendor subcircuit whose pin count does not
/// match the binding, is an error instead of a silently dangling node.
pub(crate) fn build(
    circuit: &Circuit,
    flat: &FlatBoard,
    vendor: &VendorRegistry,
) -> Result<FidelityDeck, String> {
    let removed: BTreeSet<u16> = vendor
        .iter()
        .map(|model| flat_part(flat, &model.target))
        .collect::<Option<BTreeSet<u16>>>()
        .ok_or_else(|| {
            "fidelity: a vendor model names a part that is not on the board".to_string()
        })?;
    let node_name = |node: usize| -> String {
        if node == 0 {
            "0".to_string()
        } else {
            format!("n{node}")
        }
    };
    let node_of_net = circuit.node_of_net();
    let net_nodes: Vec<Option<String>> =
        node_of_net.iter().map(|node| node.map(node_name)).collect();
    let mut net_of_node = vec![None; circuit.netlist().node_count()];
    for (net, node) in node_of_net.iter().enumerate() {
        if let Some(node) = *node {
            net_of_node[node] = Some(net as u16);
        }
    }

    let mut cards = String::from("litz fidelity\n");
    let mut models = String::new();
    let mut sources = Vec::new();
    for (index, element) in circuit.netlist().elements().iter().enumerate() {
        if let Some(Some(owner)) = circuit.element_parts().get(index)
            && removed.contains(owner)
        {
            continue;
        }
        match *element {
            Element::VoltageSource { p, .. } | Element::AcVoltageSource { p, .. } => {
                if let Some(net) = net_of_node.get(p).copied().flatten() {
                    sources.push((net, index));
                }
            }
            _ => {}
        }
        if let Some((card, model)) = element_card(element, index) {
            cards.push_str(&card);
            cards.push('\n');
            models.push_str(&model);
        }
    }

    // Vendor parts become X cards in net order, so two runs of the same
    // board produce the same deck.
    for model in vendor.iter() {
        let index = flat_part(flat, &model.target)
            .ok_or_else(|| format!("fidelity: part `{}` is not on the board", model.target))?;
        let card = model
            .card(&format!("X{index}"), |pin| {
                let pin = flat.parts[index as usize]
                    .pins
                    .iter()
                    .position(|name| name == pin)? as u16;
                let net = *flat
                    .endpoint_net
                    .get(&Endpoint::Part { part: index, pin })?;
                net_nodes.get(net as usize)?.clone()
            })
            .map_err(|error| error.to_string())?;
        cards.push_str(&card);
        cards.push('\n');
    }

    cards.push_str(&models);
    cards.push_str(&vendor.library_text());
    cards.push_str(".end\n");

    let deck = SpiceDeck::from_text("litz-fidelity.cir", &cards).map_err(render_error)?;
    Ok(FidelityDeck {
        text: deck.text.clone(),
        deck,
        net_nodes,
        sources,
        replaced: removed,
    })
}

fn flat_part(flat: &FlatBoard, id: &str) -> Option<u16> {
    flat.parts
        .iter()
        .position(|part| part.id == id)
        .map(|index| index as u16)
}

fn render_error(error: Error) -> String {
    format!("fidelity: {error}")
}

/// Turn a fidelity operating point into the board-addressed view the fast
/// solver would have returned.
///
/// The deck numbers its nodes exactly as the circuit does (`n<node>`, `0`
/// for ground), so every net voltage comes from the deck's own column.
/// Currents are read where the engine exposes them without a device probe:
/// a voltage source's branch current, a resistor's `V/R`, an inductor's
/// branch, and a diode's Shockley current from the two solved terminals.
/// A part the engine cannot measure keeps no current rather than a guess.
pub(crate) fn analog_solution(
    circuit: &Circuit,
    flat: &FlatBoard,
    deck: &FidelityDeck,
    solved: &Solution,
    config: &AnalogConfig,
) -> AnalogSolution {
    let volts: Vec<Option<f64>> = (0..circuit.node_of_net().len() as u16)
        .map(|net| deck.node_voltage(solved, net))
        .collect();
    let elements = circuit.netlist().elements();
    let mut currents = BTreeMap::new();
    let mut leds = BTreeSet::new();
    let mut lit = BTreeSet::new();
    for &(part, id) in circuit.current_elements() {
        // A vendor subcircuit replaced the built-in element, so its `V/R`
        // or Shockley current would describe an element the deck does not
        // have. The part's own current is the vendor model's to report.
        if deck.replaces(part) {
            continue;
        }
        let led = is_led(flat, part);
        if led {
            leds.insert(part);
        }
        let Some(element) = elements.get(id.0) else {
            continue;
        };
        let amps = match *element {
            Element::Resistor { a, b, ohms } => {
                match (node_volts(solved, a), node_volts(solved, b)) {
                    (Some(a), Some(b)) => Some((a - b) / ohms),
                    _ => None,
                }
            }
            Element::VoltageSource { .. } | Element::AcVoltageSource { .. } => {
                branch_current(solved, 'v', id.0)
            }
            Element::CurrentSource { amps, .. } => Some(amps),
            // A capacitor holds no current at a DC operating point.
            Element::Capacitor { .. } => Some(0.0),
            Element::Inductor { .. } => branch_current(solved, 'l', id.0),
            Element::Diode {
                anode,
                cathode,
                model,
            } => diode_current(&model, solved, anode, cathode),
            _ => None,
        };
        if let Some(amps) = amps {
            currents.insert(part, amps);
            if led && amps > config.led_lit_amps {
                lit.insert(part);
            }
        }
    }
    AnalogSolution::from_net_volts(flat, &volts, currents, leds, lit)
}

/// The solved voltage at a circuit node, ground included.
fn node_volts(solved: &Solution, node: usize) -> Option<f64> {
    if node == 0 {
        return Some(0.0);
    }
    solved
        .column(&format!("v(n{node})"))
        .and_then(|column| column.first().copied())
}

/// The branch current of a voltage source or inductor, as the deck saved it.
fn branch_current(solved: &Solution, kind: char, element: usize) -> Option<f64> {
    solved
        .column(&format!("i({kind}{element})"))
        .and_then(|column| column.first().copied())
}

/// A diode's forward current from the two terminals the deck solved.
///
/// The model written into the deck is the same saturation current and
/// ideality, so this is the element's own equation. A reverse-biased model
/// with a breakdown voltage is left unmeasured: the engine adds the
/// breakdown current, and reporting the plain junction curve there would be
/// worse than reporting nothing.
fn diode_current(
    model: &DiodeModel,
    solved: &Solution,
    anode: usize,
    cathode: usize,
) -> Option<f64> {
    let volts = node_volts(solved, anode)? - node_volts(solved, cathode)?;
    if model.breakdown_volts.is_some() && volts < 0.0 {
        return None;
    }
    let exponent = (volts / (model.emission_coefficient * THERMAL_VOLTAGE)).min(80.0);
    Some(model.saturation_current * exponent.exp_m1())
}

fn is_led(flat: &FlatBoard, part: u16) -> bool {
    flat.parts
        .get(usize::from(part))
        .is_some_and(|part| matches!(&part.engine, Engine::Builtin(engine) if engine == "led"))
}

/// One netlist element as a SPICE card plus any model card it needs.
fn element_card(element: &Element, index: usize) -> Option<(String, String)> {
    let n = |node: usize| {
        if node == 0 {
            "0".to_string()
        } else {
            format!("n{node}")
        }
    };
    let value = |number: f64| format_value(number);
    let card = match *element {
        Element::Resistor { a, b, ohms } => (
            format!("R{index} {} {} {}", n(a), n(b), value(ohms)),
            String::new(),
        ),
        Element::VoltageSource {
            p,
            n: ground,
            volts,
        } => (
            format!("V{index} {} {} DC {}", n(p), n(ground), value(volts)),
            String::new(),
        ),
        Element::AcVoltageSource {
            p,
            n: ground,
            amplitude,
            phase_deg,
        } => (
            format!(
                "V{index} {} {} DC 0 AC {} {}",
                n(p),
                n(ground),
                value(amplitude),
                value(phase_deg)
            ),
            String::new(),
        ),
        Element::CurrentSource { p, n: ground, amps } => (
            format!("I{index} {} {} {}", n(p), n(ground), value(amps)),
            String::new(),
        ),
        Element::Capacitor { a, b, farads } => (
            format!("C{index} {} {} {}", n(a), n(b), value(farads)),
            String::new(),
        ),
        Element::Inductor { a, b, henries } => (
            format!("L{index} {} {} {}", n(a), n(b), value(henries)),
            String::new(),
        ),
        Element::Diode {
            anode,
            cathode,
            model,
        } => {
            let name = format!("DM{index}");
            let mut model_card = format!(
                ".model {name} D(IS={} N={}",
                value(model.saturation_current),
                value(model.emission_coefficient)
            );
            if let Some(breakdown) = model.breakdown_volts {
                let _ = write!(model_card, " BV={} IBV=5m", value(breakdown));
            }
            model_card.push_str(")\n");
            (
                format!("D{index} {} {} {name}", n(anode), n(cathode)),
                model_card,
            )
        }
        Element::Bjt {
            collector,
            base,
            emitter,
            model,
        }
        | Element::Pnp {
            collector,
            base,
            emitter,
            model,
        } => {
            let name = format!("QM{index}");
            let kind = if matches!(*element, Element::Pnp { .. }) {
                "PNP"
            } else {
                "NPN"
            };
            let saturation = 1e-3 * (-model.vbe_on / THERMAL_VOLTAGE).exp();
            let model_card = format!(
                ".model {name} {kind}(IS={} BF={} VAF={})\n",
                value(saturation),
                value(model.beta),
                value(model.early_voltage)
            );
            (
                format!(
                    "Q{index} {} {} {} {name}",
                    n(collector),
                    n(base),
                    n(emitter)
                ),
                model_card,
            )
        }
        Element::Mosfet {
            drain,
            gate,
            source,
            model,
        } => {
            let name = format!("MM{index}");
            let model_card = format!(
                ".model {name} NMOS(VTO={} KP={} LAMBDA={})\n",
                value(model.threshold),
                value(model.k),
                value(model.lambda)
            );
            (
                format!(
                    "M{index} {} {} {} {} {name}",
                    n(drain),
                    n(gate),
                    n(source),
                    n(source)
                ),
                model_card,
            )
        }
        Element::Pmos {
            drain,
            gate,
            source,
            model,
        } => {
            let name = format!("MM{index}");
            let model_card = format!(
                ".model {name} PMOS(VTO=-{} KP={} LAMBDA={})\n",
                value(model.threshold),
                value(model.k),
                value(model.lambda)
            );
            (
                format!(
                    "M{index} {} {} {} {} {name}",
                    n(drain),
                    n(gate),
                    n(source),
                    n(source)
                ),
                model_card,
            )
        }
        Element::Transformer { .. } => return None,
        Element::OpAmp {
            plus,
            minus,
            out,
            model,
        } => {
            let midpoint = (model.rail_low + model.rail_high) * 0.5;
            let target = format!(
                "{}+{}*(V({})-V({}))",
                value(midpoint),
                value(model.gain),
                n(plus),
                n(minus)
            );
            (
                format!(
                    "B{index} {} 0 V={}",
                    n(out),
                    clamp_expression(&target, &value(model.rail_low), &value(model.rail_high))
                ),
                String::new(),
            )
        }
    };
    Some(card)
}

/// `clamp(value, low, high)` in the 3f5 B-source grammar.
///
/// Dune's deck parser implements the twenty `ptfuncs.c` functions, so
/// `min` and `max` are not available. Both are step functions already:
/// `max(a, b) = a·u(a−b) + b·u(b−a)`, and `min` swaps the operands.
fn clamp_expression(value: &str, low: &str, high: &str) -> String {
    let raised = format!("({value})*u(({value})-({low})) + ({low})*u(({low})-({value}))");
    format!("({raised})*u(({high})-({raised})) + ({high})*u(({raised})-({high}))")
}

/// SPICE accepts both `1e-6` and `0.000001`; the exponent form keeps
/// large and small values short and exact enough for a deck.
fn format_value(number: f64) -> String {
    if number == 0.0 {
        "0".to_string()
    } else {
        format!("{number:e}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use litz_spice::{ModelLibrary, VendorModel};

    #[test]
    fn values_keep_small_and_large_magnitudes() {
        assert_eq!(format_value(1e-9), "1e-9");
        assert_eq!(format_value(10_000.0), "1e4");
        assert_eq!(format_value(0.0), "0");
    }

    #[test]
    fn an_opamp_becomes_a_clamped_behavioural_source() {
        let (card, _) = element_card(
            &Element::OpAmp {
                plus: 1,
                minus: 2,
                out: 3,
                model: litz_analog::OpAmpModel {
                    gain: 1e5,
                    rail_low: 0.0,
                    rail_high: 5.0,
                },
            },
            4,
        )
        .unwrap();
        assert!(card.starts_with("B4 n3 0 V="), "{card}");
        assert!(card.contains("u("), "{card}");
        assert!(!card.contains("min(") && !card.contains("max("), "{card}");
    }

    #[test]
    fn a_vendor_part_can_be_bound_to_its_subcircuit() {
        let library = ModelLibrary::from_text(
            "gain.lib",
            ".subckt gain IN OUT\nE1 OUT 0 VALUE={V(IN)*2}\n.ends\n",
        )
        .unwrap();
        let model = VendorModel::identity("u1", library, "gain").unwrap();
        assert_eq!(model.target, "u1");
        assert_eq!(model.subcircuit, "gain");
    }

    #[test]
    fn monte_carlo_perturbs_passive_cards_deterministically() {
        let mut rng = SplitMix64::new(42);
        let deck = "litz test\nV1 n1 0 DC 5\nR1 n1 n2 1e3\nR2 n2 0 1e3\n.end\n";
        let perturbed = perturb_passive_cards(deck, 0.05, true, &mut rng);
        assert!(perturbed.contains("V1 n1 0 DC 5"));
        assert!(!perturbed.contains("R1 n1 n2 1e3\nR2 n2 0 1e3\n"));
        assert_eq!(parse_spice_value("10k"), Some(10_000.0));
        assert_eq!(parse_spice_value("4.7u"), Some(4.7e-6));
        assert_eq!(parse_spice_value("1e-9"), Some(1e-9));
        let report = MonteCarloReport::from_samples(2.5, vec![2.4, 2.5, 2.6]);
        assert_eq!(report.runs, 3);
        assert!((report.mean - 2.5).abs() < 1e-12);
        assert!((report.min - 2.4).abs() < 1e-12);
        assert!((report.max - 2.6).abs() < 1e-12);
    }
}
