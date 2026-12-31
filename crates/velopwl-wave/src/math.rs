use std::collections::BTreeMap;
type Series = BTreeMap<String, Vec<f64>>;
type Values = Result<Vec<f64>, String>;

pub fn evaluate(expr: &str, t: &[f64], series: &Series) -> Values {
    if expr.len() > 2048 || t.is_empty() || t.windows(2).any(|w| w[1] < w[0]) {
        return Err("表达式过长或时间轴无效".into());
    }
    let normalized = expr.replace("d/dt(", "ddt(").replace(['µ', 'μ'], "u");
    let mut p = Parser {
        rest: &normalized,
        t,
        series,
        budget: 256,
    };
    let result = p.expression(0, 0)?;
    if !p.rest.trim().is_empty() {
        return Err(format!("多余符号 {}", p.rest));
    }
    if result.iter().any(|x| !x.is_finite()) {
        return Err("结果超出数值范围".into());
    }
    Ok(result)
}

struct Parser<'a> {
    rest: &'a str,
    t: &'a [f64],
    series: &'a Series,
    budget: usize,
}
impl Parser<'_> {
    fn eat(&mut self, s: &str) -> bool {
        self.rest = self.rest.trim_start();
        if let Some(r) = self.rest.strip_prefix(s) {
            self.rest = r;
            true
        } else {
            false
        }
    }
    fn expression(&mut self, min: u8, depth: usize) -> Values {
        if depth > 32 || self.budget == 0 {
            return Err("表达式过于复杂".into());
        }
        self.budget -= 1;
        let mut left = if self.eat("-") {
            self.expression(4, depth + 1)?.into_iter().map(|x| -x).collect()
        } else if self.eat("+") {
            self.expression(4, depth + 1)?
        } else if self.eat("(") {
            let v = self.expression(0, depth + 1)?;
            self.close()?;
            v
        } else {
            self.atom(depth)?
        };
        loop {
            self.rest = self.rest.trim_start();
            let Some(op) = self.rest.as_bytes().first().copied() else {
                break;
            };
            let prec = match op {
                b'+' | b'-' => 1,
                b'*' | b'/' => 2,
                b'^' => 3,
                _ => break,
            };
            if prec < min {
                break;
            }
            self.rest = &self.rest[1..];
            let right = self.expression(prec + u8::from(op != b'^'), depth + 1)?;
            for (x, y) in left.iter_mut().zip(right) {
                *x = match op {
                    b'+' => *x + y,
                    b'-' => *x - y,
                    b'*' => *x * y,
                    b'/' => {
                        if y == 0. {
                            return Err("除数为零".into());
                        } else {
                            *x / y
                        }
                    }
                    _ => x.powf(y),
                }
            }
        }
        Ok(left)
    }
    fn close(&mut self) -> Result<(), String> {
        if self.eat(")") {
            Ok(())
        } else {
            Err("缺少右括号".into())
        }
    }
    fn atom(&mut self, depth: usize) -> Values {
        let s = self.rest;
        let n = self.t.len();
        if s.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
            let mut end = 0;
            for (i, b) in s.bytes().enumerate() {
                if b.is_ascii_digit()
                    || matches!(b, b'.' | b'e' | b'E')
                    || (i > 0 && matches!(b, b'+' | b'-') && matches!(s.as_bytes()[i - 1], b'e' | b'E'))
                {
                    end += 1
                } else {
                    break;
                }
            }
            let value = s[..end].parse::<f64>().map_err(|_| "数字无效")?;
            self.rest = &s[end..];
            let scale = [
                ("meg", 1e6),
                ("G", 1e9),
                ("M", 1e6),
                ("k", 1e3),
                ("K", 1e3),
                ("m", 1e-3),
                ("u", 1e-6),
                ("n", 1e-9),
                ("p", 1e-12),
                ("f", 1e-15),
            ]
            .into_iter()
            .find(|(unit, _)| self.eat(unit))
            .map_or(1., |x| x.1);
            return Ok(vec![value * scale; n]);
        }
        let len = s.bytes().take_while(u8::is_ascii_alphanumeric).count();
        let name = s[..len].to_ascii_lowercase();
        self.rest = &s[len..];
        if name == "pi" {
            return Ok(vec![std::f64::consts::PI; n]);
        }
        if name.is_empty() || !self.eat("(") {
            return Err(format!("无效表达式 {s}"));
        }
        if matches!(name.as_str(), "v" | "i" | "s") {
            let (id, rest) = self.rest.split_once(')').ok_or("探针缺少右括号")?;
            self.rest = rest;
            let key = format!("{}({})", name, id.trim());
            return self
                .series
                .get(&key)
                .filter(|v| v.len() == n)
                .cloned()
                .ok_or_else(|| format!("缺少探针数据 {key}"));
        }
        let mut a = self.expression(0, depth + 1)?;
        if matches!(name.as_str(), "min" | "max") {
            if !self.eat(",") {
                return Err("需要两个参数".into());
            }
            let b = self.expression(0, depth + 1)?;
            for (x, y) in a.iter_mut().zip(b) {
                *x = if name == "min" { x.min(y) } else { x.max(y) }
            }
        } else {
            match name.as_str() {
                "avg" | "rms" => {
                    let rms = name == "rms";
                    let mean = a.iter().map(|x| if rms { x * x } else { *x }).sum::<f64>() / n as f64;
                    a.fill(if rms { mean.sqrt() } else { mean });
                }
                "ddt" | "deriv" => {
                    let mut out = vec![0.; n];
                    for i in 1..n {
                        let dt = self.t[i] - self.t[i - 1];
                        out[i] = if dt > 0. {
                            (a[i] - a[i - 1]) / dt
                        } else {
                            out[i - 1]
                        };
                    }
                    if n > 1 {
                        out[0] = out[1]
                    }
                    a = out;
                }
                "idt" | "integral" | "integ" => {
                    let mut sum = 0.;
                    let mut prev = a[0];
                    for (i, x) in a.iter_mut().enumerate() {
                        if i > 0 {
                            sum += 0.5 * (prev + *x) * (self.t[i] - self.t[i - 1]);
                        }
                        prev = *x;
                        *x = sum;
                    }
                }
                "abs" | "sqrt" | "log10" => {
                    for x in &mut a {
                        *x = match name.as_str() {
                            "abs" => x.abs(),
                            "sqrt" => x.sqrt(),
                            _ => x.abs().max(1e-30).log10(),
                        }
                    }
                }
                _ => return Err(format!("不支持的函数 {name}")),
            }
        }
        self.close()?;
        Ok(a)
    }
}

#[test]
fn nonuniform_time_and_discontinuities() {
    let t = [0., 1., 1., 3.];
    let s = Series::from([("v(x)".into(), vec![0., 2., 3., 7.])]);
    assert_eq!(evaluate("d/dt(v(x))*2k", &t, &s).unwrap(), vec![4000.; 4]);
    assert_eq!(evaluate("idt(v(x))", &t, &s).unwrap(), vec![0., 1., 1., 11.]);
    assert!(evaluate("1/0", &t, &s).is_err());
    assert_eq!(evaluate("max(1m,1µ) + 2^3^2", &t, &s).unwrap()[0], 512.001);
}
