//! Resolve the author's destinations on the PDF owner thread; no handles leave it.
use crate::reading::{
    DestinationView as View, FitAxis as Axis, LinkTarget, OutlineEntry, PageLink,
};
use pdfium_render::prelude::*;
use std::collections::HashMap;

const PAGE: [f32; 4] = [0., 0., 1., 1.];

pub(super) fn outline(document: &PdfDocument<'_>) -> Vec<OutlineEntry> {
    let mut depths = HashMap::new();
    let mut geometry = HashMap::new();
    document
        .bookmarks()
        .iter()
        .map(|bookmark| {
            let depth = bookmark
                .parent()
                .and_then(|parent| depths.get(&parent).copied())
                .map_or(0, |d| d + 1);
            let mut resolve = |d: PdfDestination<'_>| destination(document, &d, &mut geometry);
            let target = bookmark.destination().and_then(&mut resolve).or_else(|| {
                let action = bookmark.action()?;
                let d = action.as_local_destination_action()?.destination().ok()?;
                resolve(d)
            });
            let title = bookmark
                .title()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "未命名章节".into());
            depths.insert(bookmark, depth);
            OutlineEntry {
                title,
                depth,
                page: target.map(|t| t.0),
                view: target.and_then(|t| t.1),
            }
        })
        .collect()
}

pub(super) fn links(document: &PdfDocument<'_>, page: &PdfPage<'_>) -> Vec<PageLink> {
    let mut geometry = HashMap::new();
    let source = std::cell::OnceCell::new();
    // In pdfium-render 0.9.5, links().iter() advances an ordinal while
    // FPDFLink_Enumerate expects an annotation-array cursor. An ordinary note
    // before a link then enumerates that same link twice.
    page.annotations()
        .iter()
        .filter_map(|annotation| {
            let link = annotation.as_link_annotation()?.link().ok()?;
            let mut resolve = |d: PdfDestination<'_>| {
                destination(document, &d, &mut geometry).map(|(page, v)| {
                    v.map_or(LinkTarget::Page(page), |v| LinkTarget::Destination(page, v))
                })
            };
            let target = link.destination().and_then(&mut resolve).or_else(|| {
                let action = link.action()?;
                if let Some(action) = action.as_local_destination_action() {
                    resolve(action.destination().ok()?)
                } else {
                    action.as_uri_action()?.uri().ok().map(LinkTarget::Uri)
                }
            })?;
            let transform = source.get_or_init(|| Transform::new(page).ok()).as_ref()?;
            Some(PageLink {
                bounds: transform.rect(link.rect().ok()?)?,
                target,
            })
        })
        .collect()
}

#[derive(Clone, Copy)]
struct Transform {
    origin: [f32; 2],
    dx: [f32; 2],
    dy: [f32; 2],
}
impl Transform {
    fn new(page: &PdfPage<'_>) -> Result<Self, PdfiumError> {
        let config = PdfRenderConfig::new().set_target_width(10_000);
        let sample = |x, y| -> Result<[f32; 2], PdfiumError> {
            let (px, py) = page.points_to_pixels(PdfPoints::new(x), PdfPoints::new(y), &config)?;
            let height = (10_000.0 * page.height().value / page.width().value).round();
            Ok([px as f32 / 10_000., py as f32 / height])
        };
        let origin = sample(0., 0.)?;
        let x = sample(100., 0.)?;
        let y = sample(0., 100.)?;
        Ok(Self {
            origin,
            dx: std::array::from_fn(|i| (x[i] - origin[i]) / 100.),
            dy: std::array::from_fn(|i| (y[i] - origin[i]) / 100.),
        })
    }
    fn point(self, x: Option<PdfPoints>, y: Option<PdfPoints>) -> [Option<f32>; 2] {
        std::array::from_fn(|i| {
            // PDF page rotations are quarter turns; only one source coordinate
            // contributes to each output axis. An omitted coordinate stays omitted.
            let v = if self.dx[i].abs() > self.dy[i].abs() {
                self.origin[i] + self.dx[i] * x?.value
            } else {
                self.origin[i] + self.dy[i] * y?.value
            };
            v.is_finite().then_some(v)
        })
    }
    fn rect(self, rect: PdfRect) -> Option<[f32; 4]> {
        let [Some(x), Some(y)] = self.point(Some(rect.left()), Some(rect.bottom())) else {
            return None;
        };
        let [Some(r), Some(b)] = self.point(Some(rect.right()), Some(rect.top())) else {
            return None;
        };
        Some([x.min(r), y.min(b), x.max(r), y.max(b)])
    }
}

#[derive(Clone, Copy)]
struct Geometry {
    transform: Transform,
    content: Option<[f32; 4]>,
}
fn content_bounds(page: &PdfPage<'_>, t: Transform) -> Option<[f32; 4]> {
    let mut bounds = [1f32, 1., 0., 0.];
    for item in page.objects().iter() {
        let [l, y, r, b] = t.rect(item.bounds().ok()?.to_rect())?;
        bounds = [
            bounds[0].min(l),
            bounds[1].min(y),
            bounds[2].max(r),
            bounds[3].max(b),
        ];
    }
    let b = bounds.map(|v| v.clamp(0., 1.));
    (b[2] > b[0] && b[3] > b[1]).then_some(b)
}

fn destination(
    document: &PdfDocument<'_>,
    dest: &PdfDestination<'_>,
    cache: &mut HashMap<usize, Geometry>,
) -> Option<(usize, Option<View>)> {
    use PdfDestinationViewSettings as P;
    let index = dest.page_index().ok()?;
    let page = usize::try_from(index).ok()?;
    if index >= document.pages().len() {
        return None;
    }
    let fit = |bounds, axis, point| View::Fit {
        bounds,
        axis,
        point,
    };
    let view = (|| {
        let setting = dest.view_settings().ok()?;
        match setting {
            P::Unknown => return None,
            P::FitPageToWindow => return Some(fit(PAGE, Axis::Both, [None; 2])),
            P::SpecificCoordinatesAndZoom(None, None, zoom) => {
                return Some(View::Xyz {
                    point: [None; 2],
                    zoom: zoom.filter(|z| z.is_finite() && *z > 0.),
                });
            }
            _ => (),
        }
        let needs_content = matches!(
            setting,
            P::FitBoundsToWindow
                | P::FitBoundsHorizontallyToWindow(_)
                | P::FitBoundsVerticallyToWindow(_)
        );
        if cache
            .get(&page)
            .is_none_or(|g| needs_content && g.content.is_none())
        {
            let target = document.pages().get(index).ok()?;
            let transform = Transform::new(&target).ok()?;
            let content = needs_content.then(|| content_bounds(&target, transform).unwrap_or(PAGE));
            cache.insert(page, Geometry { transform, content });
        }
        let g = cache.get(&page)?;
        let t = g.transform;
        let bounds = if needs_content { g.content? } else { PAGE };
        Some(match setting {
            P::SpecificCoordinatesAndZoom(x, y, zoom) => View::Xyz {
                point: t.point(x, y),
                zoom: zoom.filter(|z| z.is_finite() && *z > 0.),
            },
            P::FitPageHorizontallyToWindow(y) | P::FitBoundsHorizontallyToWindow(y) => {
                // Unlike XYZ, GetView maps both PDF null and literal 0 to zero
                // for these one-operand modes. Never invent a page-edge jump.
                fit(
                    bounds,
                    Axis::Width,
                    t.point(None, y.filter(|p| p.value != 0.)),
                )
            }
            P::FitPageVerticallyToWindow(x) | P::FitBoundsVerticallyToWindow(x) => fit(
                bounds,
                Axis::Height,
                t.point(x.filter(|p| p.value != 0.), None),
            ),
            P::FitPageToRectangle(r) => {
                let b = t.rect(r)?;
                if b[2] <= b[0] || b[3] <= b[1] {
                    return None;
                }
                fit(b, Axis::Both, [None; 2])
            }
            P::FitBoundsToWindow => fit(bounds, Axis::Both, [None; 2]),
            _ => return None,
        })
    })();
    Some((page, view))
}
