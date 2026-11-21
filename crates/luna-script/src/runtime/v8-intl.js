// V8's ICU locale is process-wide. Each script context supplies the App's language to Intl
// when it makes a formatter or formats a value.
((defaultLocale) => {
  const { getCanonicalLocales } = Intl;
  const { apply, construct, get } = Reflect;
  const { create, defineProperty, getOwnPropertyDescriptor } = Object;

  function withLocale(args, index) {
    const requested = args[index];
    const locales = requested === undefined ? [] : getCanonicalLocales(requested);
    defineProperty(locales, locales.length, {
      value: defaultLocale(), writable: true, enumerable: true, configurable: true,
    });
    defineProperty(args, index, { value: locales, writable: true, enumerable: true, configurable: true });
    return args;
  }

  function dateArgs(args) {
    // Treat an omitted time zone as UTC, while forwarding explicit options and their getters.
    if (args[1] !== null) {
      const options = Object(args[1]);
      const utc = new Proxy(create(null), {
        get(_, name) {
          const value = get(options, name);
          return name === "timeZone" && value === undefined ? "UTC" : value;
        },
      });
      defineProperty(args, 1, { value: utc, writable: true, enumerable: true, configurable: true });
    }
    return args;
  }

  for (const name of ["Collator", "DateTimeFormat", "DisplayNames", "DurationFormat", "ListFormat",
    "NumberFormat", "PluralRules", "RelativeTimeFormat", "Segmenter"]) {
    const original = Intl[name];
    if (typeof original !== "function") continue;
    const argsFor = name === "DateTimeFormat"
      ? (args) => dateArgs(withLocale(args, 0))
      : (args) => withLocale(args, 0);
    const handler = {
      construct(target, args, newTarget) {
        return construct(target, argsFor(args), newTarget);
      },
    };
    if (name === "Collator" || name === "DateTimeFormat" || name === "NumberFormat") {
      handler.apply = (target, recv, args) => apply(target, recv, argsFor(args));
    }
    const localized = new Proxy(original, handler);
    defineProperty(original.prototype, "constructor", { value: localized });
    Intl[name] = localized;
  }

  const dateFormat = Intl.DateTimeFormat.prototype;
  const { get: boundFormat } = getOwnPropertyDescriptor(dateFormat, "format");
  const formats = new WeakMap();
  const explicitDate = (fn) => new Proxy(fn, {
    apply(target, recv, args) {
      if (args[0] === undefined) throw new TypeError("the clock is not available in script modules");
      return apply(target, recv, args);
    },
  });
  defineProperty(dateFormat, "format", {
    get() {
      const original = apply(boundFormat, this, []);
      let wrapped = formats.get(original);
      if (wrapped === undefined) {
        wrapped = explicitDate(original);
        formats.set(original, wrapped);
      }
      return wrapped;
    },
  });
  dateFormat.formatToParts = explicitDate(dateFormat.formatToParts);

  for (const [prototype, name, index] of [
    [BigInt.prototype, "toLocaleString", 0], [Number.prototype, "toLocaleString", 0],
    [String.prototype, "toLocaleLowerCase", 0], [String.prototype, "toLocaleUpperCase", 0],
    [String.prototype, "localeCompare", 1],
  ]) {
    prototype[name] = new Proxy(prototype[name], {
      apply(target, recv, args) {
        return apply(target, recv, withLocale(args, index));
      },
    });
  }
})
