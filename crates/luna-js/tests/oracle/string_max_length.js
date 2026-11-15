// The longest string is 2^30 - 1 code units, official QuickJS's limit: what would make a
// longer one throws a RangeError before it is made, whichever method makes it and whether
// its units take a byte or two. The strings at the limit itself take a gigabyte, so the
// cases inside it are short.

function attempt(name, make) {
    try {
        var made = make();
        print(name, "made", made.length);
    } catch (e) {
        print(name, "threw", e.constructor.name);
    }
}

var max = 2 ** 30 - 1;
attempt("repeat one past", function () { return "a".repeat(max + 1); });
attempt("repeat wide one past", function () { return "€".repeat(max + 1); });
attempt("repeat three units past", function () { return "abc".repeat(357913942); });
attempt("repeat two units past", function () { return "ab".repeat(2 ** 29); });
attempt("repeat a huge count", function () { return "ab".repeat(2 ** 53); });
attempt("repeat the empty string", function () { return "".repeat(2 ** 40); });
attempt("padStart one past", function () { return "ab".padStart(max + 1); });
attempt("padEnd one past", function () { return "ab".padEnd(max + 1, "€"); });
attempt("padEnd to 2^53", function () { return "ab".padEnd(2 ** 53 - 1, "x"); });
attempt("padStart with nothing", function () { return "ab".padStart(2 ** 40, ""); });
attempt("repeat inside", function () { return "ab".repeat(2 ** 16); });
attempt("padStart inside", function () { return "€".padStart(2 ** 16, "xy"); });
