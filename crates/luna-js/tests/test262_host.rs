//! test262's host object, `$262`.

use luna_js::testing::Host;

#[test]
fn gc_runs_the_cycle_pass_and_clears_kept_objects() {
    let mut host = Host::new();
    host.install_262();
    // The target is made in a function, so that no register of the script's frame holds it.
    let source = "var f = new FinalizationRegistry(function (held) { print('cleaned', held); });
        function make() {
            var t = {}; t.self = t; var r = new WeakRef(t); f.register(t, 'held');
            print(typeof r.deref());
            return r;
        }
        var r = make();
        $262.gc();
        print(typeof r.deref());";
    if let Err(thrown) = host.run("test.js", source) {
        panic!("{}", host.describe(&thrown));
    }
    assert_eq!(host.take_output(), "object\nundefined\ncleaned held\n");
}
