// The suite in Rhai. Script functions cannot see globals, so the host binds the chunk's
// positions (an array of floats) as `this` and passes the velocities; the allocation ring is
// bound as `this` too.

fn integrate(vel, n, dt) {
    for i in 0..n {
        let o = 3 * i;
        this[o] += vel[o] * dt;
        this[o + 1] += vel[o + 1] * dt;
        this[o + 2] += vel[o + 2] * dt;
    }
}

fn mandel(w, h, maxit) {
    let count = 0;
    let wf = w.to_float();
    let hf = h.to_float();
    for py in 0..h {
        let y0 = py.to_float() / hf * 3.0 - 1.5;
        for px in 0..w {
            let x0 = px.to_float() / wf * 3.5 - 2.5;
            let x = 0.0;
            let y = 0.0;
            let i = 0;
            while i < maxit && x * x + y * y <= 4.0 {
                let xt = x * x - y * y + x0;
                y = 2.0 * x * y + y0;
                x = xt;
                i += 1;
            }
            count += i;
        }
    }
    count
}

fn host_loop(n) {
    let s = 0;
    for i in 0..n {
        s = host_add(s, 1);
    }
    s
}

fn cb(x) {
    x + 1
}

fn gc_frame(f) {
    let k = 20000;
    let l = 50000;
    for i in 0..k {
        this[(f * k + i) % l] = #{ x: i.to_float(), y: f.to_float(), z: i.to_float() * 0.5 };
    }
    let sum = 0.0;
    for j in 0..1000 {
        let r = this[j * 50];
        if type_of(r) == "map" {
            sum += r.x + r.y;
        }
    }
    sum
}
