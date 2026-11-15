// Static blocks: run with the class's fields, in order, with this the class.
var order = [];
class Config {
  static a = order.push('field a');
  static {
    order.push('block 1');
    this.fromBlock = this.a + 1;
    var local = 'block var';
    order.push(local);
  }
  static b = order.push('field b');
  static {
    order.push('block 2 sees ' + this.fromBlock);
  }
}
print(order.join(' | '));
print(Config.fromBlock, typeof local);

// A block reaches the class's private names and the bindings around it.
var outside = 'around';
class Secretive {
  static #hidden = 'hidden';
  static exposed;
  static {
    Secretive.exposed = Secretive.#hidden + ' and ' + outside;
  }
}
print(Secretive.exposed);

// A block's functions and lets are its own.
class Scoped {
  static {
    let counter = 0;
    function bump() { return ++counter; }
    bump();
    this.count = bump();
  }
}
print(Scoped.count, typeof bump, typeof counter);
