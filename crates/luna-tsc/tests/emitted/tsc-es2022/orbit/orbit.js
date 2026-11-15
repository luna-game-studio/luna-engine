// An example `platform`-deterministic script module: bodies orbiting the module's singleton,
// stepped by a fixed-step system with transcendental `Math` functions (pow, sin, cos, atan2,
// hypot, exp, log1p, tanh, cbrt). Its manifest says `determinism = "platform"`, so these are
// luna.math's and the bodies move the same on every backend and target; without it they would
// drift apart between QuickJS-NG, the compiled form and the browser. A capability spawns bodies
// as children of the singleton.
import { capability, component, f64, singleton, system, Status } from "luna";
export const Body = component("example.orbit::Body", {
    angle: f64, radius: f64, speed: f64, x: f64, y: f64, energy: f64,
});
export function load() {
    const center = singleton("example.orbit");
    system({
        name: "example.orbit.step",
        stage: "fixed",
        query: { write: [Body] },
        run(chunk) {
            const b = chunk.write(Body);
            for (let i = 0; i < chunk.len; i++) {
                const r = b.radius(i);
                const a = b.angle(i) + (b.speed(i) / Math.pow(r, 1.5)) * chunk.dt;
                const x = r * Math.cos(a), y = r * Math.sin(a);
                b.setAngle(i, Math.atan2(y, x));
                b.setX(i, x);
                b.setY(i, y);
                b.setRadius(i, Math.hypot(x, y) * (1 + 0.001 * Math.sin(3 * a)));
                const e = b.energy(i) * Math.exp(-0.01 * chunk.dt);
                b.setEnergy(i, e + Math.log1p(Math.abs(Math.tanh(x))) * 0.01 + Math.cbrt(y) * 0.001);
            }
        },
    });
    capability({
        id: "orbit.spawn", effects: "mutating",
        summary: "Spawns `count` bodies orbiting the `example.orbit` singleton; returns their entities.",
        args: { count: "integer" },
        examples: [{ args: { count: 8 }, note: "spawn eight bodies" }],
    }, (cx, { count }) => {
        if (!(count >= 1 && count <= 10000))
            throw new Status("INVALID", "`count` must be 1 to 10000");
        const entities = [];
        for (let i = 0; i < count; i++) {
            const e = cx.commands.spawn([[Body, {
                        angle: i * 0.37, radius: 1 + i * 0.05, speed: 0.5 + (i % 7) * 0.1, energy: 1,
                    }]]);
            cx.commands.attach(e, center);
            entities.push(e);
        }
        return { entities };
    });
}
//# sourceMappingURL=orbit.js.map