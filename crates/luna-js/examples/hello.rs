//! A runtime evaluating one expression: the binary the native size `luna-js` brings is
//! measured on, stripped, against an empty one built the same way.

fn main() {
    let mut rt = luna_js::Runtime::new();
    let mut cx = rt.context();
    let value = cx
        .eval("hello.js", "6 * 7")
        .expect("the expression evaluates");
    println!("{}", cx.text(&value));
}
