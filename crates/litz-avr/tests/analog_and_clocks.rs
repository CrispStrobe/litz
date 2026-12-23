//! External timer clocks, force-output strobes, the analog comparator's
//! voltages and the temperature channel, against the datasheets.

use litz_avr::{ATMEGA2560, ATTINY85, Machine};

const RJMP_SELF: u16 = 0xcfff;

const ADCSRA: u16 = 0x7a;
const ADCSRB: u16 = 0x7b;
const ADMUX: u16 = 0x7c;
const ACSR: u16 = 0x50;
const TCCR0A: u16 = 0x44;
const TCCR0B: u16 = 0x45;
const TCCR1A: u16 = 0x80;
const TCCR1B: u16 = 0x81;
const TCCR1C: u16 = 0x82;

fn idle(mut machine: Machine) -> Machine {
    machine.load_bin(&RJMP_SELF.to_le_bytes(), 0).unwrap();
    machine.boot();
    machine
}

fn uno() -> Machine {
    idle(Machine::new())
}

fn pulses(machine: &mut Machine, pin: u8, count: usize) {
    for _ in 0..count {
        machine.set_input(pin, true);
        machine.run(4);
        machine.set_input(pin, false);
        machine.run(4);
    }
}

#[test]
fn t1_counts_the_edges_its_clock_select_names() {
    let mut machine = uno();
    machine.peripherals_mut().write(TCCR1B, 0x07); // rising edge of T1 = D5
    machine.run(1000);
    assert_eq!(
        machine.peripherals().timer1.count,
        0,
        "CPU cycles do not count"
    );
    pulses(&mut machine, 5, 5);
    machine.set_input(5, true);
    assert_eq!(machine.peripherals().timer1.count, 6);

    machine.peripherals_mut().write(TCCR1B, 0x06); // falling edge
    machine.set_input(5, false);
    machine.set_input(5, true);
    assert_eq!(machine.peripherals().timer1.count, 7);
}

#[test]
fn an_external_clock_overflows_timer0_and_leaves_other_timers_alone() {
    let mut machine = uno();
    machine.peripherals_mut().write(TCCR0B, 0x07); // T0 = D4
    machine.peripherals_mut().timer0.count = 0xfe;
    pulses(&mut machine, 4, 3);
    let p = machine.peripherals();
    assert_eq!(p.timer0.count, 1);
    assert_eq!(p.timer0.tifr & 0x01, 0x01, "TOV0");
    assert_eq!(p.timer1.count, 0);
}

#[test]
fn an_output_pin_clocks_its_own_timer() {
    let mut machine = uno();
    let p = machine.peripherals_mut();
    p.write(0x2a, 0x20); // DDRD: D5 is an output
    p.write(TCCR1B, 0x07);
    for _ in 0..4 {
        p.write(0x2b, 0x20);
        p.write(0x2b, 0x00);
    }
    assert_eq!(p.timer1.count, 4);
}

#[test]
fn every_mega_timer_with_a_clock_pin_counts_it() {
    // T0 = PD7, T1 = PD6, T3 = PE6, T4 = PH7, T5 = PL2.
    for (index, tccrb) in [(0, 0x45), (1, 0x81), (3, 0x91), (4, 0xa1), (5, 0x121)] {
        let mut machine = idle(Machine::for_device(&ATMEGA2560));
        let spec = machine.device().timer(index).unwrap();
        let clock = spec.clock_pin.unwrap();
        let port = &machine.device().ports[clock.port];
        assert_eq!(port.index, clock.port);
        let (ddr, latch) = (port.ddr, port.port);
        let p = machine.peripherals_mut();
        p.write(ddr, 1 << clock.bit);
        p.write(tccrb, 0x07);
        p.write(latch, 1 << clock.bit);
        assert_eq!(p.timer(usize::from(index)).count, 1, "T{index}");
    }
}

#[test]
fn clock_select_15_of_the_attiny85_divides_by_16384() {
    let mut machine = idle(Machine::for_device(&ATTINY85));
    machine.peripherals_mut().write(0x50, 0x0f); // TCCR1
    for _ in 0..200 {
        machine.peripherals_mut().advance(82);
    }
    // 200 * 82 = 16400 cycles
    assert_eq!(machine.peripherals().timer1.count, 1);
}

#[test]
fn a_force_strobe_changes_the_output_without_a_flag() {
    let mut machine = uno();
    let p = machine.peripherals_mut();
    p.write(0x24, 0x02); // DDRB: OC1A = D9
    p.write(TCCR1A, 0xc0); // set OC1A on compare
    assert_eq!(p.timer1.oc_a_level(), Some(false));
    p.write(TCCR1C, 0x80); // FOC1A
    assert_eq!(p.timer1.oc_a_level(), Some(true));
    assert_eq!(p.read(TCCR1C), 0, "the strobe reads as zero");
    assert_eq!(p.timer1.tifr, 0);
    assert_eq!(p.timer1.count, 0);

    p.write(TCCR0A, 0x40); // toggle OC0A, normal mode
    p.write(TCCR0B, 0x80);
    assert_eq!(p.timer0.oc_a_level(), Some(true));
    p.write(TCCR0B, 0x81);
    assert_eq!(p.timer0.oc_a_level(), Some(false));
    assert_eq!(p.read(TCCR0B), 0x01);

    // In a PWM mode the strobe does nothing.
    p.write(TCCR0A, 0x43);
    p.write(TCCR0B, 0x88);
    assert_eq!(p.timer0.oc_a_level(), Some(false));
}

#[test]
fn the_comparator_compares_voltages() {
    let mut machine = uno();
    machine.set_pin_voltage(6, Some(2_000_000)); // AIN0
    machine.set_pin_voltage(7, Some(2_500_000)); // AIN1
    assert_eq!(machine.peripherals_mut().read(ACSR) & 0x20, 0);
    machine.set_pin_voltage(6, Some(2_600_000));
    assert_eq!(machine.peripherals_mut().read(ACSR) & 0x20, 0x20);
    machine.set_pin_voltage(6, None); // back to its logic level, low
    assert_eq!(machine.peripherals_mut().read(ACSR) & 0x20, 0);
}

#[test]
fn the_bandgap_replaces_the_positive_input() {
    let mut machine = uno();
    machine.peripherals_mut().write(ACSR, 0x40); // ACBG
    machine.set_pin_voltage(7, Some(1_000_000));
    assert_eq!(machine.peripherals_mut().read(ACSR) & 0x20, 0x20);
    machine.set_pin_voltage(7, Some(1_200_000));
    assert_eq!(machine.peripherals_mut().read(ACSR) & 0x20, 0);
}

#[test]
fn the_multiplexer_feeds_the_negative_input_while_the_adc_is_off() {
    let mut machine = uno();
    machine.set_pin_voltage(6, Some(2_000_000));
    machine.set_pin_voltage(7, Some(5_000_000));
    machine.set_analog_input(3, 1_500_000);
    let p = machine.peripherals_mut();
    p.write(ADMUX, 0x03);
    assert_eq!(p.read(ACSR) & 0x20, 0, "AIN1 is the higher one");
    p.write(ADCSRB, 0x40); // ACME
    assert_eq!(p.read(ACSR) & 0x20, 0x20, "ADC3 is the lower one");
    p.write(ADCSRA, 0x80); // ADEN takes the multiplexer back
    assert_eq!(p.read(ACSR) & 0x20, 0);
}

#[test]
fn acis_selects_the_edge_that_interrupts() {
    // (ACIS, flag after a rising output, flag after a falling output)
    for (mode, rising, falling) in [(0, true, true), (2, false, true), (3, true, false)] {
        let mut machine = uno();
        machine.peripherals_mut().write(ACSR, mode);
        machine.set_input(6, true);
        let up = machine.peripherals_mut().read(ACSR) & 0x10 != 0;
        machine.peripherals_mut().write(ACSR, 0x10 | mode); // clear ACI
        machine.set_input(6, false);
        let down = machine.peripherals_mut().read(ACSR) & 0x10 != 0;
        assert_eq!((up, down), (rising, falling), "ACIS = {mode}");
    }
}

#[test]
fn the_comparator_can_capture_timer1() {
    let mut machine = uno();
    let p = machine.peripherals_mut();
    p.write(TCCR1B, 0x40); // ICES1: rising edge, timer stopped
    p.timer1.count = 0x1234;
    p.write(ACSR, 0x04); // ACIC
    machine.set_input(8, true); // ICP1 is disconnected
    assert_eq!(machine.peripherals().timer1.icr, 0);
    machine.set_input(6, true);
    assert_eq!(machine.peripherals().timer1.icr, 0x1234);
    assert_eq!(machine.peripherals().timer1.tifr & 0x20, 0x20);
}

#[test]
fn the_temperature_channel_reads_the_die_temperature() {
    let mut machine = uno();
    let mut convert = |celsius| {
        machine.set_temperature(celsius);
        let p = machine.peripherals_mut();
        p.write(ADMUX, 0xc8); // 1.1 V reference, channel 8
        p.write(ADCSRA, 0xc0);
        for _ in 0..40 {
            p.advance(1);
        }
        u16::from(p.read(0x78)) | (u16::from(p.read(0x79)) << 8)
    };
    assert_eq!(convert(25), 292); // 314 mV
    assert_eq!(convert(85), 348); // 374 mV
}
