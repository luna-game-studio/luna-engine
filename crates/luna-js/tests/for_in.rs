//! `for…in`: the enumerable string keys of an object and of its prototypes.

use luna_js::heap::Value;
use luna_js::object::{Descriptor, Flags};
use luna_js::testing::Host;

/// Runs `source` on `host` and returns what it printed; fails on an exception.
fn run(host: &mut Host, source: &str) -> String {
    if let Err(thrown) = host.run("test.js", source) {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

fn printed(source: &str) -> String {
    run(&mut Host::new(), source)
}

#[test]
fn own_keys_come_as_strings_indices_first_then_in_creation_order() {
    let source = "
        var object = { b: 1, a: 2, 10: 'x', 2: 'y' }, seen = '';
        for (var key in object) seen += typeof key + ' ' + key + ', ';
        print(seen);
        seen = '';
        for (var index in ['p', 'q', 'r']) seen += index;
        print(seen, typeof index);";
    assert_eq!(
        printed(source),
        "string 2, string 10, string b, string a, \n012 string\n"
    );
}

#[test]
fn inherited_keys_follow_own_ones_each_once_and_a_hidden_own_key_hides_an_inherited_one() {
    let mut host = Host::new();
    // `hidden` is an own property that is not enumerable: the prototype's is not visited.
    let source = "
        function Parent() {}
        Parent.prototype.inherited = 1;
        Parent.prototype.shadowed = 2;
        Parent.prototype.hidden = 3;
        var child = new Parent();
        child.own = 4;
        child.shadowed = 5;";
    run(&mut host, source);
    let (global, child) = (host.rt.global(), host.rt.name("child"));
    let child = host.rt.get(&global, child.atom(), &global.clone().into());
    let child = child.unwrap().to_ref().unwrap();
    let hidden = host.rt.name("hidden");
    let not_enumerable =
        Descriptor::data(Value::int32(1), Flags::WRITABLE.with(Flags::CONFIGURABLE));
    assert!(
        host.rt
            .define_own_property(&child, &hidden, &not_enumerable)
            .unwrap()
    );
    let source = "
        var seen = '';
        for (var key in child) seen += key + ' ';
        print(seen);";
    assert_eq!(run(&mut host, source), "own shadowed inherited \n");
}

#[test]
fn a_key_deleted_before_it_is_reached_is_not_visited() {
    let source = "
        var object = { a: 1, b: 2, c: 3 }, seen = '';
        for (var key in object) { seen += key; delete object.b; }
        print(seen);
        function Parent() {}
        Parent.prototype.late = 1;
        Parent.prototype.gone = 2;
        var child = new Parent();
        child.first = 0;
        seen = '';
        for (key in child) { seen += key + ' '; delete Parent.prototype.gone; }
        print(seen);";
    assert_eq!(printed(source), "ac\nfirst late \n");
}

#[test]
fn the_head_is_a_declaration_a_name_or_a_member() {
    let source = "
        var object = { x: 1, y: 2 }, seen = '', target = {}, closures = [];
        for (let key in object) { seen += key; closures[closures.length] = function () { return key; }; }
        for (const key in object) seen += key;
        var name;
        for (name in object) seen += name;
        for (target.last in object) seen += target.last;
        for (target[seen.length] in object) ;
        print(seen, name, target.last, target[8]);
        print(closures[0](), closures[1]());
        (function () {
            'use strict';
            var kept = [];
            for (let key in object) kept[kept.length] = () => key;
            print(kept[0]() + kept[1]());
        })();";
    assert_eq!(printed(source), "xyxyxyxy y y y\nx y\nxy\n");
}

#[test]
fn break_continue_and_labels_leave_and_go_on() {
    let source = "
        var object = { a: 1, b: 2, c: 3, d: 4 }, seen = '';
        for (var key in object) { if (key == 'b') continue; if (key == 'd') break; seen += key; }
        print(seen);
        seen = '';
        outer: for (var first in object) {
            for (var second in object) {
                if (second == 'b') continue outer;
                if (first == 'c') break outer;
                seen += first + second + ' ';
            }
        }
        print(seen);
        function find(object) { for (var key in object) { try { return key; } finally { seen += '!'; } } }
        print(find(object), seen);";
    assert_eq!(printed(source), "ac\naa ba \na aa ba !\n");
}

#[test]
fn null_and_undefined_have_no_keys_and_a_primitive_is_an_object_first() {
    let source = "
        var count = 0;
        for (var key in null) count++;
        for (key in undefined) count++;
        for (key in 5) count++;
        for (key in true) count++;
        print(count, key);";
    assert_eq!(printed(source), "0 undefined\n");
}

#[test]
fn a_lexical_head_is_not_initialised_while_the_object_is_evaluated() {
    let mut host = Host::new();
    let thrown = host
        .run("test.js", "for (let key in { a: key }) ;")
        .unwrap_err();
    assert_eq!(
        host.describe(&thrown),
        "ReferenceError: cannot access 'key' before initialization"
    );
}
