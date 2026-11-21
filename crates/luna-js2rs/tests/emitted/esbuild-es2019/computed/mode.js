var Computed = ((Computed2) => {
  Computed2[Computed2["A"] = "abc".length] = "A";
  Computed2[Computed2["B"] = 2] = "B";
  return Computed2;
})(Computed || {});
var Text = /* @__PURE__ */ ((Text2) => {
  Text2["A"] = "a";
  Text2[Text2["B"] = 2] = "B";
  return Text2;
})(Text || {});
export {
  Computed,
  Text
};
//# sourceMappingURL=mode.js.map
