#[derive(Clone, Copy)]
enum Num {
    Int(i64),
    Float(f64),
}

impl Num {
    fn f(self) -> f64 {
        match self {
            Num::Int(i) => i as f64,
            Num::Float(f) => f,
        }
    }
}

/// A constant arithmetic expression, as Godot's `Expression` evaluates one: integers stay
/// integers (`7/2` is 3), `%` takes integers only, `**` is a power; `PI`, `TAU`, `INF`, `NAN`.
struct Parser<'a> {
    s: &'a [u8],
    at: usize,
    depth: u8,
}

impl Parser<'_> {
    fn skip(&mut self) {
        while self.s.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
    }

    fn eat(&mut self, tok: &str) -> bool {
        self.skip();
        if self.s[self.at..].starts_with(tok.as_bytes()) {
            self.at += tok.len();
            true
        } else {
            false
        }
    }

    fn nested(&mut self, parse: fn(&mut Self) -> Option<Num>) -> Option<Num> {
        if self.depth >= 64 {
            return None;
        }
        self.depth += 1;
        let result = parse(self);
        self.depth -= 1;
        result
    }

    fn add(&mut self) -> Option<Num> {
        let mut a = self.mul()?;
        loop {
            if self.eat("+") {
                a = arith(a, self.mul()?, '+')?;
            } else if self.eat("-") {
                a = arith(a, self.mul()?, '-')?;
            } else {
                return Some(a);
            }
        }
    }

    fn mul(&mut self) -> Option<Num> {
        let mut a = self.nested(Self::unary)?;
        loop {
            self.skip();
            let op = match self.s.get(self.at) {
                Some(b'*') if self.s.get(self.at + 1) != Some(&b'*') => '*',
                Some(b'/') => '/',
                Some(b'%') => '%',
                _ => return Some(a),
            };
            self.at += 1;
            a = arith(a, self.nested(Self::unary)?, op)?;
        }
    }

    fn unary(&mut self) -> Option<Num> {
        if self.eat("-") {
            return Some(match self.nested(Self::unary)? {
                Num::Int(i) => Num::Int(i.wrapping_neg()),
                Num::Float(f) => Num::Float(-f),
            });
        }
        if self.eat("+") {
            return self.nested(Self::unary);
        }
        self.power()
    }

    fn power(&mut self) -> Option<Num> {
        let mut a = self.atom()?;
        while self.eat("**") {
            a = arith(a, self.nested(Self::unary)?, '^')?;
        }
        Some(a)
    }

    fn atom(&mut self) -> Option<Num> {
        if self.eat("(") {
            let v = self.nested(Self::add)?;
            return self.eat(")").then_some(v);
        }
        self.skip();
        let rest = &self.s[self.at..];
        let word = rest
            .iter()
            .take_while(|c| c.is_ascii_alphanumeric() || **c == b'_' || **c == b'.')
            .count();
        let w = std::str::from_utf8(&rest[..word]).ok()?;
        // An exponent's sign belongs to the number.
        let mut len = word;
        if w.starts_with(|c: char| c.is_ascii_digit() || c == '.')
            && !w.starts_with("0x")
            && !w.starts_with("0b")
            && w.ends_with(['e', 'E'])
            && matches!(rest.get(word), Some(b'+' | b'-'))
        {
            len += 1 + rest[word + 1..]
                .iter()
                .take_while(|c| c.is_ascii_digit())
                .count();
        }
        let w = std::str::from_utf8(&rest[..len]).ok()?;
        self.at += len;
        let v = match w {
            "PI" => Num::Float(std::f64::consts::PI),
            "TAU" => Num::Float(std::f64::consts::TAU),
            "INF" => Num::Float(f64::INFINITY),
            "NAN" => Num::Float(f64::NAN),
            _ if w.starts_with("0x") => Num::Int(i64::from_str_radix(&w[2..], 16).ok()?),
            _ if w.starts_with("0b") => Num::Int(i64::from_str_radix(&w[2..], 2).ok()?),
            _ if w.bytes().all(|c| c.is_ascii_digit()) && !w.is_empty() => {
                Num::Int(w.parse().ok()?)
            }
            _ if w.starts_with(|c: char| c.is_ascii_digit() || c == '.') => {
                Num::Float(w.parse().ok()?)
            }
            _ => return None,
        };
        Some(v)
    }
}

fn arith(a: Num, b: Num, op: char) -> Option<Num> {
    Some(match (a, b) {
        (Num::Int(x), Num::Int(y)) => Num::Int(match op {
            '+' => x.wrapping_add(y),
            '-' => x.wrapping_sub(y),
            '*' => x.wrapping_mul(y),
            '/' if y == 0 => return None,
            '/' => x.wrapping_div(y),
            '%' if y == 0 => return None,
            '%' => x.wrapping_rem(y),
            _ => (x as f64).powf(y as f64) as i64,
        }),
        _ if op == '%' => return None,
        (a, b) => {
            let (x, y) = (a.f(), b.f());
            Num::Float(match op {
                '+' => x + y,
                '-' => x - y,
                '*' => x * y,
                '/' => x / y,
                _ => x.powf(y),
            })
        }
    })
}

/// The value of constant expression `s`, or `None` when it does not parse or divides an
/// integer by zero.
pub fn evaluate(s: &str) -> Option<f64> {
    let mut p = Parser {
        s: s.as_bytes(),
        at: 0,
        depth: 0,
    };
    let v = p.add()?;
    p.skip();
    (p.at == s.len()).then(|| v.f())
}
