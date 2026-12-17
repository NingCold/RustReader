use super::{Item, Line, Rect};
#[cfg(test)]
mod tests;

pub(super) struct Band {
    top: f32,
    bottom: f32,
    cut: f32,
    starts: [f32; 2],
    em: f32,
}
pub(super) struct Parts {
    pub above: Vec<Item>,
    pub left: Vec<Item>,
    pub right: Vec<Item>,
    pub below: Vec<Item>,
}

fn supported(pairs: &[(&Line, &Line)], width: f32, minimum: usize) -> Option<Band> {
    let mut best = None;
    let mut support = minimum - 1;
    for (a, b) in pairs {
        let cut = (a.r.r + b.r.l) * 0.5;
        if !(width * 0.20..width * 0.8).contains(&cut) {
            continue;
        }
        let peers = pairs
            .iter()
            .filter(|(l, r)| {
                l.r.r + 4. < cut
                    && cut < r.r.l - 4.
                    && (r.r.l - b.r.l).abs() <= b.style.size.max(r.style.size) * 2.
            })
            .collect::<Vec<_>>();
        if peers.len() > support {
            support = peers.len();
            let mut sizes = peers
                .iter()
                .flat_map(|(l, r)| [l.style.size, r.style.size])
                .collect::<Vec<_>>();
            sizes.sort_by(f32::total_cmp);
            best = Some(Band {
                top: peers
                    .iter()
                    .map(|(l, r)| l.r.t.min(r.r.t))
                    .fold(f32::INFINITY, f32::min),
                bottom: peers
                    .iter()
                    .map(|(l, r)| l.r.b.max(r.r.b))
                    .fold(f32::NEG_INFINITY, f32::max),
                cut,
                starts: [
                    peers
                        .iter()
                        .map(|(l, _)| l.r.l)
                        .fold(f32::INFINITY, f32::min),
                    peers
                        .iter()
                        .map(|(_, r)| r.r.l)
                        .fold(f32::INFINITY, f32::min),
                ],
                em: sizes[sizes.len() / 2],
            });
        }
    }
    best
}
pub(super) fn detect(rows: &[Vec<Line>], width: f32) -> Result<Option<Band>, String> {
    if rows.iter().filter(|r| r.len() > 2).count() >= 2 {
        return Err("检测到三栏或表格式排版，暂不能可靠还原阅读顺序。".into());
    }
    let paired = rows
        .iter()
        .filter(|r| r.len() == 2)
        .map(|r| (&r[0], &r[1]))
        .collect::<Vec<_>>();
    if let Some(band) = supported(&paired, width, 2) {
        return Ok(Some(band));
    }
    // Staggered baselines need extra evidence: three disjoint pairs, each
    // vertically adjacent across the same gutter. A lone tab/indent is not enough.
    let mut paired = Vec::new();
    let mut i = 0;
    while i + 1 < rows.len() {
        let ([a], [b]) = (rows[i].as_slice(), rows[i + 1].as_slice()) else {
            i += 1;
            continue;
        };
        let (l, r) = if a.r.l < b.r.l { (a, b) } else { (b, a) };
        if (l.base - r.base).abs() <= l.style.size.max(r.style.size)
            && r.r.l - l.r.r > 18.
            && r.r.l - l.r.l > width * 0.24
        {
            paired.push((l, r));
            i += 2;
        } else {
            i += 1
        }
    }
    Ok(supported(&paired, width, 3))
}

const OVERLAP: &str = "跨栏对象穿过正文，无法可靠还原阅读顺序。";
impl Band {
    fn side(&self, r: Rect) -> Option<usize> {
        // A long left tail can extend past the midpoint of the whitespace
        // between two SHORT witness lines while still clearing the right column.
        if r.l < self.cut && r.r <= self.starts[1] - 4. {
            Some(0)
        } else if r.l >= self.cut {
            Some(1)
        } else {
            None
        }
    }
    fn adjacent(&self, candidate: &Item, near: &Item, side: usize) -> bool {
        let r = candidate.rect();
        let n = near.rect();
        let gap = (r.t - n.b).max(n.t - r.b);
        let overlap = r.r.min(n.r) - r.l.max(n.l);
        let aligned =
            (r.l - self.starts[side]).abs() <= 2. * self.em || (r.l - n.l).abs() <= 1.5 * self.em;
        match (candidate, near) {
            (Item::Text(line), Item::Text(prev)) => {
                let ratio = line.style.size / self.em;
                gap <= 1.8 * self.em
                    && aligned
                    && ((0.78..=1.30).contains(&ratio) || line.style.like(prev.style))
            }
            // A plate and its caption can be narrower/indented and have a
            // smaller font. Neither can bridge a large blank section break.
            _ => gap <= 1.5 * self.em && (aligned || overlap >= 0.35 * r.w().min(n.w())),
        }
    }
    pub(super) fn partition(&self, items: Vec<Item>) -> Result<Parts, String> {
        let mut ceiling = f32::NEG_INFINITY;
        let mut floor = f32::INFINITY;
        for r in items
            .iter()
            .map(Item::rect)
            .filter(|r| self.side(*r).is_none())
        {
            if r.b <= self.top {
                ceiling = ceiling.max(r.b)
            } else if r.t >= self.bottom {
                floor = floor.min(r.t)
            } else {
                return Err(OVERLAP.into());
            }
            if items
                .iter()
                .map(Item::rect)
                .any(|q| self.side(q).is_some() && q.intersects(r))
            {
                return Err(OVERLAP.into());
            }
        }
        let mut owners = vec![None; items.len()];
        let (mut top, mut bottom) = (self.top, self.bottom);
        for side in 0..2 {
            let mut ids = (0..items.len())
                .filter(|&i| self.side(items[i].rect()) == Some(side))
                .collect::<Vec<_>>();
            ids.sort_by(|&i, &j| items[i].rect().t.total_cmp(&items[j].rect().t));
            let core = |i: &usize| {
                let r = items[*i].rect();
                r.b > self.top && r.t < self.bottom
            };
            let Some(mut first) = ids.iter().position(core) else {
                return Err(OVERLAP.into());
            };
            let mut last = ids.iter().rposition(core).unwrap();
            while first > 0
                && items[ids[first - 1]].rect().t >= ceiling
                && self.adjacent(&items[ids[first - 1]], &items[ids[first]], side)
            {
                first -= 1;
            }
            while last + 1 < ids.len()
                && items[ids[last + 1]].rect().b <= floor
                && self.adjacent(&items[ids[last + 1]], &items[ids[last]], side)
            {
                last += 1;
            }
            for &i in &ids[first..=last] {
                owners[i] = Some(side);
                let r = items[i].rect();
                top = top.min(r.t);
                bottom = bottom.max(r.b);
            }
        }
        let mut p = Parts {
            above: vec![],
            left: vec![],
            right: vec![],
            below: vec![],
        };
        for (item, owner) in items.into_iter().zip(owners) {
            match owner {
                Some(0) => p.left.push(item),
                Some(_) => p.right.push(item),
                None if item.rect().b <= top => p.above.push(item),
                None if item.rect().t >= bottom => p.below.push(item),
                None => return Err(OVERLAP.into()),
            }
        }
        if p.left
            .iter()
            .map(|i| i.rect().r)
            .fold(f32::NEG_INFINITY, f32::max)
            + 4.
            > p.right
                .iter()
                .map(|i| i.rect().l)
                .fold(f32::INFINITY, f32::min)
        {
            return Err(OVERLAP.into());
        }
        Ok(p)
    }
}
