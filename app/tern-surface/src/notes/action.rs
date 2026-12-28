//! A program's action on text selected in its Markdown.
//!
//! An `md` node in `main` with `selection_action` (`{act, label, icon?}`)
//! offers it as a small badge at the end of a selection in its text:
//! `button.sf-note-badge.sf-select-act` in the notes' overlay, showing the
//! icon, else the label. A click sends the node's `action` event, its
//! `value` the selected `text` as drawn and the bytes `from..to` of the
//! node's Markdown source it stands for.
//!
//! The badge shows once the selection has held still for [`STILL_MS`] with
//! nothing pressed, so never during a drag, and between the clicks of a
//! triple click only when the third comes later than that. Every
//! [`crate::View::fit`] compares the selection to the one seen last
//! ([`watch`]): another one takes the badge down, and so does a click on it,
//! for as long as that selection stays. A selection over several nodes acts
//! on the last of them with an action, with the part in it.
//!
//! It stands right of the selection's end where the line has room there,
//! else on the line above (below, where that is out of sight), so it never
//! covers the words that follow on the line, and clear of the notes' badges
//! and the selection's drag handles.

use std::{cell::RefCell, rc::Rc};

use serde_json::{Map, json};
use stencil_hash::HashSet;
use stencil_term::{Kind, Node, surface::EpochId};
use stencil_ui::{
	Document, Event, EventKind, InlineStyle, NodeId, Tag, TextPos, TimerId,
	css::{Keyword, Property},
	gfx,
	input::Selection,
};
use tern_icons::Icon;

use super::{Length, Stamp, drawn_el, drop_layer, overlay};
use crate::{
	find, icons,
	kinds::{self, chips, doc::STILL_MS},
	props::Props,
	view::{self, Cx, Mounted, State},
};

/// Longest action name (bytes).
const ACT_MAX: usize = 64;
/// Longest label (characters); the rest is cut.
const LABEL_MAX: usize = 80;
/// Gap (CSS px) between the end of a line and the badge after it.
const GAP: f32 = 6.0;
/// Widest badge (CSS px); a longer label ends in an ellipsis.
const WIDTH_MAX: f32 = 240.0;

/// A node's `selection_action`.
struct Action<'a> {
	act:   &'a str,
	label: &'a str,
	icon:  Option<Icon>,
}

impl<'a> Action<'a> {
	/// The action `node` offers; `None` without one, or with an `act` or
	/// `label` that is none.
	fn of(node: &'a Node) -> Option<Self> {
		if node.kind() != Kind::Md {
			return None;
		}
		let p = Props(node.props()).obj("selection_action")?;
		// `=` parts an action's name from its value elsewhere.
		let act = p.str("act").filter(|act| {
			(1..=ACT_MAX).contains(&act.len())
				&& act.bytes().all(|b| b.is_ascii_graphic() && b != b'=')
		})?;
		let label = p.str("label")?.trim();
		let end = label
			.char_indices()
			.nth(LABEL_MAX)
			.map_or(label.len(), |(at, _)| at);
		(!label.is_empty()).then(|| Self {
			act,
			label: &label[..end],
			icon: p.str("icon").and_then(icons::named),
		})
	}
}

/// The action offered on the window's selection (the view state's).
#[derive(Default)]
pub(super) struct Offer {
	/// The nodes with an action, as last drawn.
	nodes: HashSet<String>,
	/// The selection as last seen ([`current`]).
	seen:  Option<Selection>,
	/// How far it came.
	phase: Phase,
}

impl Offer {
	/// Whether a badge is drawn.
	pub(super) const fn shown(&self) -> bool {
		matches!(self.phase, Phase::Shown(_))
	}
}

/// How far a selection came to its badge.
#[derive(Default)]
enum Phase {
	/// Nothing to offer: none in this view, no action on it, or it ran.
	#[default]
	Idle,
	/// It must hold still until this timer fires.
	Still(TimerId),
	/// It held still, but its press goes on.
	Held,
	/// The next fit draws its badge.
	Due,
	/// Its badge is drawn.
	Shown(Badge),
}

/// A drawn badge.
struct Badge {
	/// The node it acts on.
	node:   String,
	/// Its element.
	button: NodeId,
	/// The node's revision its action was read from.
	epoch:  Option<EpochId>,
	/// The action drawn: its name, label and icon.
	act:    String,
	label:  String,
	icon:   Option<Icon>,
	/// What its place was measured from; `None` while its node is not drawn.
	placed: Option<Placed>,
	/// Its top (window px in `main`) on the line above, unless it stands
	/// beside the line.
	above:  Option<f32>,
}

/// What a badge's place was measured from.
#[derive(PartialEq)]
struct Placed {
	node:    Stamp,
	width:   f32,
	zoom:    f32,
	size:    Option<gfx::Size>,
	/// The boxes in `main` it keeps clear of.
	taken:   Vec<gfx::Rect>,
	/// Its place on the line above is out of sight.
	clipped: bool,
}

/// The part of the selection in a node.
struct Covered {
	start: TextPos,
	end:   TextPos,
	from:  usize,
	to:    usize,
}

/// The part of the selection in drawn `md` node `m`; `None` when it covers
/// none of its source.
fn covered(ui: &Document, m: &Mounted) -> Option<Covered> {
	let texts = find::drawn_nodes(ui, m.el);
	let (start, end) = stencil_ui::input::selection_ends(ui, &texts)?;
	let (from, to) = kinds::md::source_span(ui, m, start, end)?;
	(from < to).then_some(Covered { start, end, from, to })
}

/// Keeps whether `node`, being drawn, has an action.
pub(crate) fn drawn(st: &mut State, node: &Node) {
	let nodes = &mut st.chrome.notes.offer.nodes;
	if Action::of(node).is_none() {
		nodes.remove(node.id());
	} else if !nodes.contains(node.id()) {
		nodes.insert(node.id().to_owned());
	}
}

/// Forgets the nodes no longer in `doc`.
pub(crate) fn prune(st: &mut State, doc: &stencil_term::Document) {
	let nodes = &mut st.chrome.notes.offer.nodes;
	nodes.retain(|id| doc.get(id).is_some());
}

/// The window's selection, when it holds anything and a node here whose
/// program listens has an action.
fn current(ui: &Document, st: &State) -> Option<Selection> {
	if st.chrome.notes.offer.nodes.is_empty() || !st.host.listens {
		return None;
	}
	ui.input().selection().filter(|s| s.anchor != s.focus)
}

/// Whether [`watch`] or [`fit`] has something to do.
pub(crate) fn due(ui: &Document, st: &State) -> bool {
	let offer = &st.chrome.notes.offer;
	match offer.phase {
		Phase::Due => true,
		Phase::Held if !ui.input().selection_held() => true,
		_ => offer.seen != current(ui, st),
	}
}

/// Follows the window's selection: one that changed loses its badge, and
/// one in this view's `main` starts holding still for the next.
pub(crate) fn watch(ui: &mut Document, st: &mut State, rc: &Rc<RefCell<State>>) {
	let now = current(ui, st);
	let offer = &mut st.chrome.notes.offer;
	if offer.seen == now {
		if matches!(offer.phase, Phase::Held) && !ui.input().selection_held() {
			offer.phase = Phase::Due;
		}
		return;
	}
	offer.seen = now;
	hide(ui, st);
	let main = st.regions[0];
	if now.is_none_or(|s| {
		[s.anchor, s.focus]
			.iter()
			.all(|at| !ui.inclusive_ancestors(at.node).any(|n| n == main))
	}) {
		return;
	}
	let timer = view::after(ui, main, rc, STILL_MS, |st, ui| {
		if ui.input().selection_held() {
			st.chrome.notes.offer.phase = Phase::Held;
			return;
		}
		// The host fits the view in the next frame.
		st.chrome.notes.offer.phase = Phase::Due;
		st.dirty = true;
		let now = ui.now;
		ui.wake_at(now);
	});
	st.chrome.notes.offer.phase = Phase::Still(timer);
}

/// Takes the badge down, or stops waiting to show one.
fn hide(ui: &mut Document, st: &mut State) {
	let main = st.regions[0];
	let notes = &mut st.chrome.notes;
	match std::mem::take(&mut notes.offer.phase) {
		Phase::Still(timer) => ui.cancel_timer_for(main, timer),
		Phase::Shown(badge) => {
			ui.remove(badge.button);
			drop_layer(ui, notes);
		},
		Phase::Idle | Phase::Held | Phase::Due => {},
	}
}

/// The last node of `main` with an action the selection covers some of.
fn find_node(cx: &Cx<'_>) -> Option<String> {
	let doc = cx.surface.doc();
	let mut stack = vec![doc.get("main")?];
	while let Some(node) = stack.pop() {
		stack.extend(doc.children(node));
		if Action::of(node).is_some()
			&& drawn_el(cx.ui, cx.st, node.id()).is_some()
			&& cx
				.st
				.nodes
				.get(node.id())
				.is_some_and(|m| covered(cx.ui, m).is_some())
		{
			return Some(node.id().to_owned());
		}
	}
	None
}

/// Draws the badge of a selection that held still, and keeps a drawn one at
/// the end of its selection as the text lays out again; true when the DOM
/// changed.
pub(super) fn fit(cx: &mut Cx<'_>) -> bool {
	if matches!(cx.st.chrome.notes.offer.phase, Phase::Due) {
		cx.st.chrome.notes.offer.phase = Phase::Idle;
		let Some(node) = find_node(cx) else {
			return false;
		};
		let button = cx.ui.create(Tag::Button);
		cx.ui.add_class(button, "sf-note-badge");
		cx.ui.add_class(button, "sf-select-act");
		cx.ui.set_attr(button, "type", "button");
		// A press leaves the selection and the keyboard where they are.
		cx.ui.set_attr(button, "data-preserve-focus", "");
		cx.on(button, EventKind::Click, clicked);
		let main = cx.st.regions[0];
		let layer = overlay(cx.ui, main, &mut cx.st.chrome.notes.layer);
		cx.ui.append(layer, button);
		cx.st.chrome.notes.offer.phase = Phase::Shown(Badge {
			node,
			button,
			epoch: None,
			act: String::new(),
			label: String::new(),
			icon: None,
			placed: None,
			above: None,
		});
	}
	if !cx.st.chrome.notes.offer.shown() {
		return false;
	}
	// Lent out, so that the notes and nodes can be read beside it.
	let Phase::Shown(mut badge) = std::mem::take(&mut cx.st.chrome.notes.offer.phase) else {
		return false;
	};
	let changed = place(cx, &mut badge);
	cx.st.chrome.notes.offer.phase = Phase::Shown(badge);
	changed.unwrap_or_else(|| {
		hide(cx.ui, cx.st);
		true
	})
}

/// Draws the look and place of `badge` where they changed: whether they
/// did, or `None` when its node or the node's action or selection is gone.
fn place(cx: &mut Cx<'_>, badge: &mut Badge) -> Option<bool> {
	let main = cx.st.regions[0];
	let button = badge.button;
	let doc = cx.surface.doc();
	let node = doc.get(&badge.node)?;
	let epoch = doc.node_epoch(node);
	let mut changed = false;
	if badge.epoch != Some(epoch) {
		badge.epoch = Some(epoch);
		let action = Action::of(node)?;
		changed = badge.act != action.act || badge.label != action.label || badge.icon != action.icon;
		if changed {
			dress(cx.ui, button, &action);
			action.act.clone_into(&mut badge.act);
			action.label.clone_into(&mut badge.label);
			badge.icon = action.icon;
		}
	}
	let Some(el) = drawn_el(cx.ui, cx.st, node.id()) else {
		// Scrolled out of what `main` mounts, between the nodes holding the
		// selection's ends: hidden until it is drawn again.
		if badge.placed.take().is_some() {
			let none = InlineStyle::new().with(Property::Display, Keyword::None);
			cx.ui.set_style(button, none);
			changed = true;
		}
		return Some(changed);
	};
	let region = cx.ui.rect(main).raw();
	let zoom = cx.ui.current_zoom(main).max(f32::EPSILON);
	let sight = cx.ui.visible_part(main).map_or(0.0, |[top, _]| top);
	let has_box = cx.ui.node(button).layout().has_box;
	let mut taken = cx.st.chrome.notes.badges(cx.ui);
	let handles = cx.ui.selection_handles();
	taken.extend(handles.iter().map(|&r| r - region.origin()));
	let mut placed = Placed {
		node: Stamp {
			el,
			layout: cx.ui.layout_revision(el),
			text: cx.ui.text_revision(el),
			rect: cx.ui.rect(el).raw() - region.origin(),
		},
		width: region.w,
		zoom,
		size: has_box.then(|| cx.ui.rect(button).raw().size()),
		taken,
		clipped: badge.above.is_some_and(|top| top < sight),
	};
	if badge.placed.as_ref() == Some(&placed) {
		return Some(changed);
	}
	let part = covered(cx.ui, cx.st.nodes.get(node.id())?)?;
	// Laid out once at a place that fits any badge, then by its size.
	let size = placed.size.unwrap_or_default();
	let at;
	(at, badge.above) = spot(cx.ui, el, &part, region, sight, &placed.taken, size, GAP * zoom)?;
	placed.clipped = badge.above.is_some_and(|top| top < sight);
	badge.placed = Some(placed);
	cx.ui.set_style(
		button,
		InlineStyle::new()
			.with(Property::Left, Length::Px(at.x / zoom))
			.with(Property::Top, Length::Px(at.y / zoom))
			.with(Property::MaxWidth, Length::Px((region.w / zoom).min(WIDTH_MAX))),
	);
	Some(true)
}

/// Gives `button` the icon of `action` with its label as the tooltip, else
/// the label.
fn dress(ui: &mut Document, button: NodeId, action: &Action<'_>) {
	ui.set_attr(button, "aria-label", action.label.to_owned());
	ui.toggle_class(button, "icon", action.icon.is_some());
	if action.icon.is_some() {
		ui.set_attr(button, "title", action.label.to_owned());
		chips::set_icon(ui, button, action.icon);
	} else {
		ui.remove_attr(button, "title");
		ui.set_text(button, action.label);
	}
}

/// Where in `region`, the box of `main` (window px from its origin) shown
/// from `sight` down, a badge of `size` stands for `part` of the text of
/// `el`, clear of the boxes `taken`; with its top on the line above, unless
/// it stands beside the line.
#[expect(clippy::too_many_arguments, reason = "one place's measurements")]
fn spot(
	ui: &Document,
	el: NodeId,
	part: &Covered,
	region: gfx::Rect,
	sight: f32,
	taken: &[gfx::Rect],
	size: gfx::Size,
	gap: f32,
) -> Option<(gfx::Vec2, Option<f32>)> {
	let rects = ui.text_rects(part.start, part.end);
	let line = *rects.last()?;
	// In text that runs right to left the end is the line box's left.
	let end = ui
		.caret_rect(part.end)
		.filter(|caret| caret.y < line.bottom() && caret.bottom() > line.y)
		.map_or_else(|| line.right(), |caret| caret.x);
	let ltr = end > line.center().x;
	let after = line.right() + gap;
	let probe = gfx::Vec2::new(after + size.w, line.center().y);
	let free = ltr
		&& after + size.w <= region.right()
		&& ui
			.text_position_in(el, probe)
			.and_then(|at| ui.caret_rect(at))
			.is_none_or(|next| {
				next.x <= line.right() + 1.0 || next.y >= line.bottom() || next.bottom() <= line.y
			});
	// The taken box a badge at `at` would overlap.
	let under = |at: gfx::Vec2| {
		taken.iter().find(|t| {
			at.x < t.right() && at.x + size.w > t.x && at.y < t.bottom() && at.y + size.h > t.y
		})
	};
	let line = line - region.origin();
	let beside = gfx::Vec2::new(line.right() + gap, line.center().y - size.h / 2.0);
	if free && under(beside).is_none() {
		return Some((beside, None));
	}
	let x = (end - region.x - size.w / 2.0)
		.min(region.w - size.w)
		.max(0.0);
	let mut above = gfx::Vec2::new(x, line.y - size.h);
	while let Some(t) = under(above) {
		above.y = t.y - size.h;
	}
	let mut at = above;
	if above.y < sight {
		at.y = line.bottom();
		while let Some(t) = under(at) {
			at.y = t.bottom();
		}
	}
	Some((at, Some(above.y)))
}

/// A click on the badge: the program hears what is selected, and the badge
/// goes.
fn clicked(st: &mut State, ui: &mut Document, ev: &mut Event) {
	ev.stop();
	let Phase::Shown(badge) = &st.chrome.notes.offer.phase else {
		return;
	};
	let (id, act) = (badge.node.clone(), badge.act.clone());
	let part = st.nodes.get(&id).and_then(|m| covered(ui, m));
	hide(ui, st);
	if let Some(Covered { start, end, from, to }) = part {
		let text = stencil_ui::input::text_between(ui, start, end);
		let mut fields = Map::new();
		fields.insert("value".into(), json!({ "text": text, "from": from, "to": to }));
		view::queue_fields(st, ui, &id, &act, fields, ev.mods);
	}
}
