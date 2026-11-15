// The arguments object of sloppy code maps its indices to the parameters.
function deleted(a) {
    delete arguments[0];
    arguments[0] = 5;
    return [a, arguments[0]].join();
}
print(deleted(1));

function defined(a) {
    Object.defineProperty(arguments, '0', { value: 3 });
    var first = a;
    Object.defineProperty(arguments, '0', { writable: false });
    a = 9;
    return [first, arguments[0], a].join();
}
print(defined(1));

function accessor(a) {
    Object.defineProperty(arguments, '0', { get: function () { return 'getter'; } });
    a = 2;
    return [a, arguments[0]].join();
}
print(accessor(1));

function unmappedByWrite(a) {
    Object.defineProperty(arguments, '0', { writable: false });
    a = 4;
    arguments[0] = 6;
    return [a, arguments[0]].join();
}
print(unmappedByWrite(1));

function nonEnumerable(a) {
    Object.defineProperty(arguments, '0', { enumerable: false });
    a = 7;
    return [arguments[0], Object.keys(arguments).length].join();
}
print(nonEnumerable(1, 2));

function beyond(a) {
    arguments[1] = 2;
    return [arguments.length, a].join();
}
print(beyond(1));

function callee() { return arguments.callee === callee; }
print(callee());
var descriptor = (function () { return Object.getOwnPropertyDescriptor(arguments, 'callee'); })();
print(descriptor.writable, descriptor.enumerable, descriptor.configurable);

function strict(a) {
    'use strict';
    arguments[0] = 2;
    var thrower = Object.getOwnPropertyDescriptor(arguments, 'callee');
    try { arguments.callee; } catch (error) { print(error.constructor.name); }
    try { arguments.callee = 1; } catch (error) { print(error.constructor.name); }
    return [a, typeof thrower.get, thrower.get === thrower.set, thrower.enumerable, thrower.configurable].join();
}
print(strict(1));

function withDefaults(a = 0) {
    arguments[0] = 2;
    return a;
}
print(withDefaults(1));
