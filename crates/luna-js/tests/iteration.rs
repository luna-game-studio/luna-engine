//! The iteration protocol: how `for…of` and destructuring step an iterator and close it.

use luna_js::testing::Host;

/// Runs `source` and returns what it printed; fails on an exception.
fn printed(source: &str) -> String {
    let mut host = Host::new();
    if let Err(thrown) = host.run("test.js", source) {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

#[test]
fn an_iterator_closed_by_a_throw_keeps_the_original_exception() {
    let source = "
        var closed = 0;
        var iterable = { [Symbol.iterator]() { return {
            next() { return { value: undefined, done: false }; },
            return() { closed++; throw new RangeError('from return'); },
        }; } };
        try {
            for (var x of iterable) throw new TypeError('from the body');
        } catch (error) {
            print(error.constructor.name, error.message, closed);
        }
        try {
            var [a = (() => { throw new SyntaxError('from a default'); })()] = iterable;
        } catch (error) {
            print(error.constructor.name, closed);
        }";
    assert_eq!(
        printed(source),
        "TypeError from the body 1\nSyntaxError 2\n"
    );
}

#[test]
fn a_return_method_that_throws_on_a_break_propagates_its_exception() {
    let source = "
        var closed = 0;
        var iterable = { [Symbol.iterator]() { return {
            next() { return { value: 1, done: false }; },
            return() { closed++; throw new RangeError('from return'); },
        }; } };
        try {
            for (var x of iterable) break;
        } catch (error) {
            print(error.constructor.name, error.message, closed);
        }
        var notAnObject = { [Symbol.iterator]() { return {
            next() { return { value: 1, done: false }; },
            return() { closed++; return 1; },
        }; } };
        try {
            for (var x of notAnObject) break;
        } catch (error) {
            print(error.constructor.name, closed);
        }";
    assert_eq!(printed(source), "RangeError from return 1\nTypeError 2\n");
}

#[test]
fn array_destructuring_does_not_read_past_what_it_needs() {
    let source = "
        function counting(limit) {
            var log = { next: 0, returned: 0 };
            return { log, [Symbol.iterator]() { var i = 0; return {
                next() { log.next++; return { value: i, done: i++ >= limit }; },
                return() { log.returned++; return {}; },
            }; } };
        }
        var c = counting(5);
        var [a, b] = c;
        print(a, b, c.log.next, c.log.returned);
        c = counting(1);
        var [d, e, f] = c;
        print(d, e, f, c.log.next, c.log.returned);
        c = counting(5);
        var [, , ...rest] = c;
        print(rest.length, c.log.next, c.log.returned);
        c = counting(5);
        var [] = c;
        print(c.log.next, c.log.returned);";
    assert_eq!(
        printed(source),
        "0 1 2 1\n0 undefined undefined 2 0\n3 6 0\n0 1\n"
    );
}
