// Private fields, methods and accessors.
class Account {
  #balance = 0;
  static #count = 0;
  constructor(initial) {
    this.#balance = initial;
    Account.#count++;
  }
  #check(amount) { return amount <= this.#balance; }
  get #summary() { return 'balance ' + this.#balance; }
  set #deposit(amount) { this.#balance += amount; }
  withdraw(amount) {
    if (!this.#check(amount)) return 'refused';
    this.#balance -= amount;
    return this.#summary;
  }
  add(amount) { this.#deposit = amount; return this.#summary; }
  static count() { return Account.#count; }
  static #secret() { return 'static secret'; }
  static reveal() { return this.#secret(); }
  static isAccount(o) { return #balance in o; }
  compound() { this.#balance += 5; this.#balance *= 2; return this.#balance++; }
}

var a = new Account(10);
print(a.withdraw(4), a.withdraw(100), a.add(3));
new Account(1);
print(Account.count(), Account.reveal());
print(Account.isAccount(a), Account.isAccount({}), Account.isAccount(Account));
print(a.compound(), a.withdraw(0));
print(Object.keys(a).length, Object.getOwnPropertyNames(a).length, Object.getOwnPropertySymbols(a).length);

// Reading another class's private name throws a TypeError.
class Other {
  #balance = 'other';
  static read(o) { return o.#balance; }
}
try {
  Other.read(a);
} catch (error) {
  print(error.constructor.name);
}
try {
  Account.reveal.call({});
} catch (error) {
  print(error.constructor.name);
}

// A nested class may shadow a private name; the outer one stays reachable outside it.
class Outer {
  #x = 'outer';
  static make() {
    class Inner {
      #x = 'inner';
      read(o) { return o.#x; }
    }
    return new Inner();
  }
  read() { return this.#x; }
  readInner(inner) { try { return this.#x + ' ' + inner.read(this); } catch (e) { return e.constructor.name; } }
}
var outer = new Outer();
var inner = Outer.make();
print(outer.read(), inner.read(inner), outer.readInner(inner));

// Private names in arrows and in optional chains.
class Chain {
  #value = 42;
  get(o) { var arrow = () => o?.#value; return arrow(); }
  call() { return this.#method?.(); }
  #method() { return 'called'; }
}
var chain = new Chain();
print(chain.get(chain), chain.get(null), chain.call());

// Destructuring into a private field.
class Target {
  #a;
  set(values) { [this.#a] = values; return this.#a; }
}
print(new Target().set(['destructured']));
