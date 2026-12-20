use super::*;
pub(super) struct Draft {
    pub tool: Select,
    points: Vec<Pos2>,
    hover: Pos2,
    mode: usize,
    modifiers: egui::Modifiers,
    bounds: Rect,
}
impl Draft {
    pub fn begin(tool: Select, at: Pos2, mods: egui::Modifiers, combine: usize) -> Self {
        let mode = match (mods.shift, mods.alt) {
            (true, true) if tool != Select::Quick => 3,
            (true, false) => 1,
            (_, true) => 2,
            _ => combine,
        };
        Self {
            tool,
            points: vec![at],
            hover: at,
            mode,
            modifiers: mods,
            bounds: Rect::from_two_pos(at, at),
        }
    }
    pub fn pop(&mut self) -> bool {
        self.points.pop();
        self.points.is_empty()
    }
    pub fn vertex(&mut self, pt: Pos2, scale: f32, double: bool) -> bool {
        if self.points.len() >= 3 && (double || self.points[0].distance(pt) * scale < 8.) {
            return true;
        }
        if self.points.len() < 512 {
            self.points.push(pt);
        }
        self.hover = pt;
        false
    }
    pub fn extend(&mut self, pt: Pos2, dims: Vec2, scale: f32, mods: egui::Modifiers) {
        self.hover = pt;
        let start = self.points[0];
        let mut delta = pt - start;
        if mods.shift && !self.modifiers.shift {
            let side = delta.abs().max_elem();
            delta = vec2(delta.x.signum() * side, delta.y.signum() * side);
        }
        self.bounds = match self.tool {
            Select::Row => Rect::from_min_size(pos2(0., pt.y.floor()), vec2(dims.x, 1.)),
            Select::Column => Rect::from_min_size(pos2(pt.x.floor(), 0.), vec2(1., dims.y)),
            _ if mods.alt && !self.modifiers.alt => Rect::from_center_size(start, delta.abs() * 2.),
            _ => Rect::from_two_pos(start, start + delta),
        };
        if matches!(self.tool, Select::Lasso | Select::Quick)
            && self.points.last().unwrap().distance(pt) * scale >= 1.5
        {
            if self.points.len() >= 512 {
                self.points = self.points.iter().step_by(2).copied().collect();
            }
            self.points.push(pt);
        }
    }
    pub fn finish(self, t: &Tools, doc: &mut PhotoDocument) -> Result<(), String> {
        let mut params = json!({"mode":(["replace","add","subtract","intersect"][self.mode]),"antiAlias":true,"sampleAllLayers":t.sample_all});
        let x = self.bounds.left().floor() as i32;
        let y = self.bounds.top().floor() as i32;
        let w = self.bounds.right().ceil() as i32 - x;
        let h = self.bounds.bottom().ceil() as i32 - y;
        let point = [self.hover.x, self.hover.y];
        let command = match self.tool {
            Select::Rectangle | Select::Ellipse | Select::Row | Select::Column => {
                if !self.bounds.is_positive() {
                    if self.mode == 0 && doc.document.selection.is_some() {
                        doc.layer_command("select.deselect", json!({}))?;
                    }
                    return Ok(());
                }
                params["x"] = json!(x);
                params["y"] = json!(y);
                params["width"] = json!(w);
                params["height"] = json!(h);
                params["ellipse"] = json!(self.tool == Select::Ellipse);
                if self.tool == Select::Row {
                    params["line"] = json!("row");
                }
                if self.tool == Select::Column {
                    params["line"] = json!("column");
                }
                "select.rect"
            }
            Select::Quick | Select::Lasso | Select::Polygon => {
                params["points"] =
                    json!(self.points.iter().map(|p| [p.x, p.y]).collect::<Vec<_>>());
                if self.tool == Select::Quick {
                    params["size"] = json!(t.quick);
                    "select.quick"
                } else {
                    if self.points.len() < 3 {
                        return Ok(());
                    }
                    params["polygonal"] = json!(self.tool == Select::Polygon);
                    "select.lasso"
                }
            }
            Select::Object => {
                if self.bounds.is_positive() {
                    params["rect"] = json!([x, y, w, h]);
                } else {
                    params["point"] = json!(point);
                }
                "select.object"
            }
            Select::Wand => {
                params["x"] = json!(point[0]);
                params["y"] = json!(point[1]);
                params["tolerance"] = json!(t.tolerance);
                params["contiguous"] = json!(t.contiguous);
                "select.magicWand"
            }
        };
        doc.layer_command(command, params).map(|_| ())
    }
    pub fn overlay(&self, p: &Painter, picture: Rect, dims: Vec2, t: &Tools) {
        let map = |pt| canvas::position(picture, dims, pt);
        let rect = Rect::from_two_pos(map(self.bounds.min), map(self.bounds.max));
        let mut points = match self.tool {
            Select::Polygon | Select::Lasso | Select::Quick => {
                self.points.iter().copied().map(map).collect::<Vec<_>>()
            }
            Select::Ellipse => (0..=96)
                .map(|i| {
                    rect.center()
                        + Vec2::angled(i as f32 * std::f32::consts::TAU / 96.) * rect.size() * 0.5
                })
                .collect(),
            _ => vec![
                rect.min,
                rect.right_top(),
                rect.max,
                rect.left_bottom(),
                rect.min,
            ],
        };
        if self.tool == Select::Polygon {
            for &pt in &points {
                p.circle_filled(pt, 3., FOCUS);
            }
            points.push(map(self.hover));
        }
        if self.tool == Select::Quick {
            let size = t.quick as f32 * picture.width() / dims.x;
            p.add(egui::Shape::line(
                points.clone(),
                Stroke::new(size, Color32::from_rgba_unmultiplied(238, 206, 141, 50)),
            ));
            p.circle_stroke(map(self.hover), size * 0.5, Stroke::new(1.0_f32, TEXT));
        }
        if points.len() > 1 {
            p.add(egui::Shape::line(
                points.clone(),
                Stroke::new(2.0_f32, Color32::BLACK),
            ));
            p.extend(egui::Shape::dashed_line(
                &points,
                Stroke::new(1.0_f32, Color32::WHITE),
                4.,
                4.,
            ));
        }
    }
}
