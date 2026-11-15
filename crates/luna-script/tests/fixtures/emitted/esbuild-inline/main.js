import { component, f64, system } from "luna";
const A = component("t.js.fault::A", { x: f64 });
function load() {
  system({
    name: "t.js.fault.check",
    stage: "fixed",
    query: { read: [A] },
    run(chunk) {
      const a = chunk.read(A);
      for (let i = 0; i < chunk.len; i++) {
        const x = a.x(i);
        if (x < 0) {
          throw new RangeError(`row ${i} holds ${x}`);
        }
      }
    }
  });
}
export {
  A,
  load
};
//# sourceMappingURL=data:application/json;base64,ewogICJ2ZXJzaW9uIjogMywKICAic291cmNlcyI6IFsiLi4vc3JjL21haW4udHMiXSwKICAic291cmNlc0NvbnRlbnQiOiBbIi8vIEEgbW9kdWxlIHdob3NlIHN5c3RlbSByZWZ1c2VzIGEgbmVnYXRpdmUgbnVtYmVyLCB0byBzZWUgd2hlcmUgaXRzIGZhdWx0IGlzIHJlcG9ydGVkLlxuXG5pbXBvcnQgeyBjb21wb25lbnQsIGY2NCwgc3lzdGVtIH0gZnJvbSBcImx1bmFcIjtcbmltcG9ydCB0eXBlIHsgQ2h1bmsgfSBmcm9tIFwibHVuYVwiO1xuXG5leHBvcnQgY29uc3QgQSA9IGNvbXBvbmVudChcInQuanMuZmF1bHQ6OkFcIiwgeyB4OiBmNjQgfSk7XG5cbmV4cG9ydCBmdW5jdGlvbiBsb2FkKCk6IHZvaWQge1xuICBzeXN0ZW0oe1xuICAgIG5hbWU6IFwidC5qcy5mYXVsdC5jaGVja1wiLFxuICAgIHN0YWdlOiBcImZpeGVkXCIsXG4gICAgcXVlcnk6IHsgcmVhZDogW0FdIH0sXG4gICAgcnVuKGNodW5rOiBDaHVuaykge1xuICAgICAgY29uc3QgYSA9IGNodW5rLnJlYWQoQSk7XG4gICAgICBmb3IgKGxldCBpID0gMDsgaSA8IGNodW5rLmxlbjsgaSsrKSB7XG4gICAgICAgIGNvbnN0IHg6IG51bWJlciA9IGEueChpKTtcbiAgICAgICAgaWYgKHggPCAwKSB7XG4gICAgICAgICAgdGhyb3cgbmV3IFJhbmdlRXJyb3IoYHJvdyAke2l9IGhvbGRzICR7eH1gKTtcbiAgICAgICAgfVxuICAgICAgfVxuICAgIH0sXG4gIH0pO1xufVxuIl0sCiAgIm1hcHBpbmdzIjogIkFBRUEsU0FBUyxXQUFXLEtBQUssY0FBYztBQUdoQyxNQUFNLElBQUksVUFBVSxpQkFBaUIsRUFBRSxHQUFHLElBQUksQ0FBQztBQUUvQyxTQUFTLE9BQWE7QUFDM0IsU0FBTztBQUFBLElBQ0wsTUFBTTtBQUFBLElBQ04sT0FBTztBQUFBLElBQ1AsT0FBTyxFQUFFLE1BQU0sQ0FBQyxDQUFDLEVBQUU7QUFBQSxJQUNuQixJQUFJLE9BQWM7QUFDaEIsWUFBTSxJQUFJLE1BQU0sS0FBSyxDQUFDO0FBQ3RCLGVBQVMsSUFBSSxHQUFHLElBQUksTUFBTSxLQUFLLEtBQUs7QUFDbEMsY0FBTSxJQUFZLEVBQUUsRUFBRSxDQUFDO0FBQ3ZCLFlBQUksSUFBSSxHQUFHO0FBQ1QsZ0JBQU0sSUFBSSxXQUFXLE9BQU8sQ0FBQyxVQUFVLENBQUMsRUFBRTtBQUFBLFFBQzVDO0FBQUEsTUFDRjtBQUFBLElBQ0Y7QUFBQSxFQUNGLENBQUM7QUFDSDsiLAogICJuYW1lcyI6IFtdCn0K
