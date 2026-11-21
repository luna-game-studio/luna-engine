// V8's ICU locale is process-wide. Each script context supplies the App's language to Intl
// when it makes a formatter or formats a value.
((defaultLocale) => {
  const { getCanonicalLocales } = Intl;
  const { apply, construct } = Reflect;
  const { defineProperty } = Object;

  function withLocale(args, index) {
    const requested = args[index];
    const locales = requested === undefined ? [] : getCanonicalLocales(requested);
    defineProperty(locales, locales.length, {
      value: defaultLocale(), writable: true, enumerable: true, configurable: true,
    });
    defineProperty(args, index, { value: locales, writable: true, enumerable: true, configurable: true });
    return args;
  }

  for (const name of ["Collator", "DateTimeFormat", "DisplayNames", "DurationFormat", "ListFormat",
    "NumberFormat", "PluralRules", "RelativeTimeFormat", "Segmenter"]) {
    const original = Intl[name];
    if (typeof original !== "function") continue;
    const handler = {
      construct(target, args, newTarget) {
        return construct(target, withLocale(args, 0), newTarget);
      },
    };
    if (name === "Collator" || name === "DateTimeFormat" || name === "NumberFormat") {
      handler.apply = (target, recv, args) => apply(target, recv, withLocale(args, 0));
    }
    const localized = new Proxy(original, handler);
    defineProperty(original.prototype, "constructor", { value: localized });
    Intl[name] = localized;
  }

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
