// The one host function QuickJS-NG compiled to wasm32 imports: microseconds since the epoch.
export function __rquickjs_host_now_us() {
  return (performance.timeOrigin + performance.now()) * 1000;
}
