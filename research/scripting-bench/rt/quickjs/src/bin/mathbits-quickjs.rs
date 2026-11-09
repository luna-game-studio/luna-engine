//! Prints `{"engine": "quickjs-ng-native", "bits": ...}` with `scripts/mathbits.js`'s result.

fn main() {
    println!(
        "{{\"engine\":\"quickjs-ng-native\",\"bits\":{}}}",
        rt_quickjs::mathbits()
    );
}
