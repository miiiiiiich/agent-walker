//! The bundled art as closed rings of points in its 1024 space: the `<g>`'s
//! one `translate(..) scale(..)` applied and every cubic sampled into
//! straight segments.

use std::mem;

use anyhow::{Context as _, Result, bail, ensure};

const CUBIC_SAMPLES: u8 = 8;

pub(in crate::share::profile_badge) type Point = [f64; 2];

struct Transform {
    translate: Point,
    scale: Point,
}

impl Transform {
    fn parse(art: &str) -> Result<Self> {
        let mut values = art.split("transform=\"").skip(1);
        let value = values.next().context("the art has no transform")?;
        ensure!(
            values.next().is_none(),
            "the art has more than one transform"
        );
        let value = value.split('"').next().unwrap_or_default().trim();
        let (translate, scale) = value
            .strip_prefix("translate(")
            .and_then(|rest| rest.split_once(')'))
            .and_then(|(translate, rest)| {
                let scale = rest
                    .trim_start()
                    .strip_prefix("scale(")?
                    .strip_suffix(')')?;
                Some((translate, scale))
            })
            .with_context(|| format!("unsupported transform {value:?}"))?;
        Ok(Self {
            translate: pair(translate)?,
            scale: pair(scale)?,
        })
    }

    fn apply(&self, point: Point) -> Point {
        [
            self.translate[0] + self.scale[0] * point[0],
            self.translate[1] + self.scale[1] * point[1],
        ]
    }
}

#[derive(Clone, Copy)]
enum Token {
    Command(u8),
    Number(f64),
}

pub(in crate::share::profile_badge) fn rings(art: &str) -> Result<Vec<Vec<Point>>> {
    let transform = Transform::parse(art)?;
    let mut rings = Vec::new();
    for data in path_data(art) {
        rings.extend(parse(data?, &transform)?);
    }
    ensure!(!rings.is_empty(), "the art has no closed shape");
    Ok(rings)
}

fn pair(text: &str) -> Result<Point> {
    let (x, y) = text
        .split_once(',')
        .with_context(|| format!("expected two numbers in {text:?}"))?;
    Ok([number(x.trim())?, number(y.trim())?])
}

fn number(text: &str) -> Result<f64> {
    let value: f64 = text
        .parse()
        .with_context(|| format!("not a number: {text:?}"))?;
    ensure!(value.is_finite(), "not a finite number: {text:?}");
    Ok(value)
}

fn path_data(art: &str) -> impl Iterator<Item = Result<&str>> {
    art.match_indices("d=\"")
        .filter(|(index, _)| {
            art.get(..*index)
                .is_some_and(|before| before.ends_with(|ch: char| ch.is_ascii_whitespace()))
        })
        .map(|(index, attribute)| {
            art.get(index.saturating_add(attribute.len())..)
                .and_then(|rest| rest.split_once('"'))
                .map(|(data, _)| data)
                .context("unterminated path data")
        })
}

fn tokens(data: &str) -> Result<Vec<Token>> {
    let bytes = data.as_bytes();
    let digits = |mut index: usize| {
        while bytes.get(index).is_some_and(u8::is_ascii_digit) {
            index = index.saturating_add(1);
        }
        index
    };
    let mut tokens = Vec::new();
    let mut index = 0;
    while let Some(&byte) = bytes.get(index) {
        if byte.is_ascii_whitespace() || byte == b',' {
            index = index.saturating_add(1);
        } else if byte.is_ascii_alphabetic() {
            tokens.push(Token::Command(byte));
            index = index.saturating_add(1);
        } else {
            let start = index;
            if byte == b'-' {
                index = index.saturating_add(1);
            }
            index = digits(index);
            if bytes.get(index) == Some(&b'.') {
                index = digits(index.saturating_add(1));
            }
            let Some(text) = data
                .get(start..index)
                .filter(|text| text.bytes().any(|digit| digit.is_ascii_digit()))
            else {
                bail!("unexpected {:?} in path data", char::from(byte));
            };
            tokens.push(Token::Number(number(text)?));
        }
    }
    Ok(tokens)
}

fn numbers<const N: usize>(tokens: &mut impl Iterator<Item = Token>) -> Result<[f64; N]> {
    let mut values = [0.0; N];
    for value in &mut values {
        let Some(Token::Number(number)) = tokens.next() else {
            bail!("a path command is missing a number");
        };
        *value = number;
    }
    Ok(values)
}

fn parse(data: &str, transform: &Transform) -> Result<Vec<Vec<Point>>> {
    let mut tokens = tokens(data)?.into_iter().peekable();
    let mut rings = Vec::new();
    let mut ring = Vec::new();
    let mut command = None;
    let mut current: Point = [0.0, 0.0];
    let mut start: Point = [0.0, 0.0];
    while let Some(&token) = tokens.peek() {
        if let Token::Command(letter) = token {
            command = Some(letter);
            tokens.next();
        }
        let letter = command.context("path data starts with a number")?;
        let relative = letter.is_ascii_lowercase();
        let at = |from: Point, offset: [f64; 2]| {
            if relative {
                [from[0] + offset[0], from[1] + offset[1]]
            } else {
                offset
            }
        };
        match letter.to_ascii_uppercase() {
            b'Z' => {
                close(&mut rings, &mut ring);
                // The pen returns to the subpath's start, and a relative `m`
                // after `z` measures from there, not from the last point.
                current = start;
                ensure!(
                    !matches!(tokens.peek(), Some(Token::Number(_))),
                    "a number follows a closepath"
                );
            }
            b'M' => {
                close(&mut rings, &mut ring);
                current = at(current, numbers::<2>(&mut tokens)?);
                start = current;
                ring.push(transform.apply(current));
                command = Some(if relative { b'l' } else { b'L' });
            }
            b'L' => {
                current = at(current, numbers::<2>(&mut tokens)?);
                ring.push(transform.apply(current));
            }
            b'C' => {
                let [x1, y1, x2, y2, x, y] = numbers::<6>(&mut tokens)?;
                let p0 = current;
                let (c1, c2, p3) = (at(p0, [x1, y1]), at(p0, [x2, y2]), at(p0, [x, y]));
                for step in 1..=CUBIC_SAMPLES {
                    let progress = f64::from(step) / f64::from(CUBIC_SAMPLES);
                    let remaining = 1.0 - progress;
                    let bezier = |from: f64, first: f64, second: f64, to: f64| {
                        remaining * remaining * remaining * from
                            + 3.0 * remaining * remaining * progress * first
                            + 3.0 * remaining * progress * progress * second
                            + progress * progress * progress * to
                    };
                    let point = [
                        bezier(p0[0], c1[0], c2[0], p3[0]),
                        bezier(p0[1], c1[1], c2[1], p3[1]),
                    ];
                    ring.push(transform.apply(point));
                }
                current = p3;
            }
            _ => bail!("unsupported path command {:?}", char::from(letter)),
        }
    }
    close(&mut rings, &mut ring);
    Ok(rings)
}

fn close(rings: &mut Vec<Vec<Point>>, ring: &mut Vec<Point>) {
    let points = mem::take(ring);
    if points.len() >= 3 {
        rings.push(points);
    }
}
