use luna_js::testing::Host;
fn status(field: &str) -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|line| line.starts_with(field)).unwrap();
    line.split_whitespace().nth(1).unwrap().parse().unwrap()
}
unsafe extern "C" {
    fn malloc_trim(pad: usize) -> i32;
}
fn reset_peak() {
    unsafe { malloc_trim(0) };
    std::fs::write("/proc/self/clear_refs", "5").unwrap();
}
#[test]
fn zz_peak() {
    for unit in std::env::var("ZZ_UNITS").unwrap().split('|') {
        for how in ["eval(t)", "Function(t)"] {
            let mut host = Host::new();
            let n = 4_000_000 / unit.len();
            host.run("setup.js", &format!("var t = {unit:?}.repeat({n});"))
                .unwrap();
            host.rt.collect();
            reset_peak();
            let before = status("VmHWM:").max(status("VmRSS:"));
            let r = host.run(
                "work.js",
                &format!("try {{ {how}; }} catch (e) {{ String(e).slice(0, 80) }}"),
            );
            let grown = status("VmHWM:").saturating_sub(before) << 10;
            println!(
                "ZZ {unit:?} {how}: {} bytes/byte ok={}",
                grown / (n * unit.len()) as u64,
                r.is_ok()
            );
        }
    }
}
