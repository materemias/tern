//! An `md` node's action on a selection in its text (`selection_action`):
//! when its badge shows, where it stands and what a click tells the program.

use serde_json::{Value, json};
use stencil_math::Vec2;
use stencil_ui::{Modifiers, NodeId, NodeKind, Pointer, PointerButton, TextPos, gfx::Rect};

use crate::support::Pane;

/// Longer than a selection holds still before its badge shows (ms).
const STILL: f64 = 400.0;

/// An `md` node offering `expand`.
fn offering(id: &str, text: &str) -> Value {
	json!({"id": id, "k": "md", "p": {
		"text": text,
		"selection_action": {"act": "expand", "label": "Expand", "icon": "sparkles"},
	}})
}

fn showing(nodes: &[Value]) -> Pane {
	let mut pane = Pane::new();
	pane.main(nodes);
	pane
}

/// The badges drawn.
fn badges(pane: &Pane) -> Vec<NodeId> {
	pane.app.ui.query_all(".sf-select-act").expect("selector")
}

/// The boxes of the first `words` drawn in node `id`, which lie in one text
/// node.
fn boxes(pane: &Pane, id: &str, words: &str) -> Vec<Rect> {
	let ui = &pane.app.ui;
	let mut stack = vec![pane.el(id).expect("drawn")];
	while let Some(n) = stack.pop() {
		let node = ui.node(n);
		if let NodeKind::Text(t) = &node.kind
			&& let Some(at) = t.find(words)
		{
			let to = at + words.len();
			return ui
				.text_rects(TextPos::new(ui, n, at), TextPos::new(ui, n, to))
				.into_vec();
		}
		stack.extend(node.children.iter().rev());
	}
	panic!("no {words:?} drawn in {id}");
}

/// Where a drag over `words` of node `id` starts and ends.
fn ends(pane: &Pane, id: &str, words: &str) -> (Vec2, Vec2) {
	let boxes = boxes(pane, id, words);
	let (first, last) = (boxes[0], boxes[boxes.len() - 1]);
	(Vec2::new(first.x + 0.5, first.center().y), Vec2::new(last.right() - 0.5, last.center().y))
}

fn drag(pane: &mut Pane, from: Vec2, to: Vec2) {
	pane.press(from, 1);
	pane.move_to(to);
	pane.release(to);
	pane.sync();
}

/// Lets `ms` pass, running the timers due.
fn wait(pane: &mut Pane, ms: f64) {
	pane.pass(ms);
	pane.app.ui.run_callbacks();
	pane.sync();
}

/// Drags over `words` of node `id` and waits for its badge.
fn select(pane: &mut Pane, id: &str, words: &str) {
	let (from, to) = ends(pane, id, words);
	drag(pane, from, to);
	wait(pane, STILL);
}

/// Clicks the one badge and returns the events that sent.
fn take(pane: &mut Pane) -> Vec<Value> {
	pane.events();
	let badge = badges(pane)[0];
	let at = pane.app.ui.rect(badge).raw().center();
	pane.move_to(at);
	pane.press(at, 1);
	pane.release(at);
	pane.sync();
	pane.events()
}

/// The event a click sends for bytes `from..to` of node `id`, read `text`.
fn event(id: &str, text: &str, from: usize, to: usize) -> Value {
	json!({"ev": "action", "sf": "s1", "id": id, "act": "expand",
		"value": {"text": text, "from": from, "to": to}})
}

#[test]
fn a_badge_shows_once_the_gesture_is_over_and_only_where_offered() {
	let text = "One two three four five";
	let mut p =
		showing(&[json!({"id": "plain", "k": "md", "p": {"text": text}}), offering("m", text)]);
	let (from, to) = ends(&p, "m", "two three");
	p.press(from, 1);
	p.move_to(to);
	p.sync();
	wait(&mut p, STILL);
	assert!(badges(&p).is_empty(), "the drag goes on, held still");
	p.release(to);
	p.sync();
	assert_eq!(badges(&p).len(), 1);
	let badge = badges(&p)[0];
	let ui = &p.app.ui;
	let named = |name: &str| {
		ui.attr(badge, name)
			.and_then(|v| v.text().map(|v| v.into_owned()))
	};
	assert_eq!(named("aria-label").as_deref(), Some("Expand"));
	assert_eq!(named("title").as_deref(), Some("Expand"));

	// A node without the prop, and a selection cleared by a plain click.
	select(&mut p, "plain", "two three");
	assert!(badges(&p).is_empty());
	assert!(!stencil_ui::input::selection_text(&p.app.ui).is_empty());
}

#[test]
fn a_badge_waits_for_a_double_click_to_hold_still() {
	let mut p = showing(&[offering("m", "One two three")]);
	let at = boxes(&p, "m", "two")[0].center();
	for clicks in 1..=2 {
		p.press(at, clicks);
		p.release(at);
		p.sync();
	}
	wait(&mut p, 100.0);
	assert!(badges(&p).is_empty(), "a third click may follow");
	wait(&mut p, STILL);
	assert_eq!(take(&mut p), [event("m", "two", 4, 7)]);
}

#[test]
fn a_click_sends_the_selection_once_and_the_badge_stays_away() {
	let mut p = showing(&[offering("m", "Say **hello** to [the hello](https://a.test) now.")]);
	select(&mut p, "m", "the hello");
	let want = event("m", "the hello", 18, 27);
	assert_eq!(take(&mut p), std::slice::from_ref(&want));
	assert_eq!(stencil_ui::input::selection_text(&p.app.ui), "the hello", "still selected");
	wait(&mut p, STILL);
	wait(&mut p, STILL);
	assert!(badges(&p).is_empty(), "not again for the same selection");
	assert!(p.events().is_empty());
	// Selected anew, it is offered anew.
	let at = boxes(&p, "m", "now")[0].center();
	drag(&mut p, at, at);
	select(&mut p, "m", "the hello");
	assert_eq!(take(&mut p), [want]);
}

#[test]
fn clearing_or_changing_the_selection_hides_the_badge_and_sends_nothing() {
	let mut p = showing(&[offering("m", "One two three four five")]);
	select(&mut p, "m", "two");
	p.events();
	let at = boxes(&p, "m", "five")[0].center();
	p.press(at, 1);
	p.release(at);
	p.sync();
	assert!(badges(&p).is_empty(), "cleared");
	assert!(p.events().is_empty());

	select(&mut p, "m", "two");
	// ⇧-click extends the selection without a drag.
	let to = ends(&p, "m", "four").1;
	let mods = Modifiers { shift: true, ..Modifiers::default() };
	for down in [true, false] {
		let (x, y, button, pointer) = (to.x, to.y, PointerButton::Primary, Pointer::default());
		p.app.ui.handle_input(if down {
			stencil_ui::InputEvent::PointerDown { x, y, button, clicks: 1, pointer, mods }
		} else {
			stencil_ui::InputEvent::PointerUp { x, y, button, pointer, mods }
		});
	}
	p.sync();
	assert!(badges(&p).is_empty(), "changed");
	wait(&mut p, STILL);
	assert_eq!(take(&mut p), [event("m", "two three four", 4, 18)]);
}

#[test]
fn a_badge_goes_with_its_prop_and_its_node() {
	let text = "One two three";
	let mut p = showing(&[offering("m", text), json!({"id": "t", "k": "text", "p": {"text": "x"}})]);
	select(&mut p, "m", "two");
	p.frame(json!([["set", "m", {"selection_action": null}]]));
	p.sync();
	p.sync();
	assert!(badges(&p).is_empty(), "no longer offered");

	let mut p = showing(&[offering("m", text), json!({"id": "t", "k": "text", "p": {"text": "x"}})]);
	select(&mut p, "m", "two");
	assert_eq!(badges(&p).len(), 1);
	p.frame(json!([["del", "m"]]));
	p.sync();
	p.sync();
	assert!(badges(&p).is_empty(), "its node is gone");
}

#[test]
fn offsets_count_bytes_and_tell_repeated_sentences_apart() {
	let text = "Árvíztűrő **😀 tükör** fúró.\n\nUgyanaz a mondat.\n\nUgyanaz a mondat.";
	let mut p = showing(&[offering("m", text)]);
	select(&mut p, "m", "😀 tükör");
	let from = text.find('😀').expect("there");
	let want = event("m", "😀 tükör", from, from + "😀 tükör".len());
	assert_eq!(take(&mut p), [want]);

	// The second of two paragraphs reading the same.
	let line = boxes(&p, "m", "Ugyanaz a mondat.")[0];
	let all = p.app.ui.query_all(".sf-md p").expect("selector");
	let step = p.app.ui.rect(all[2]).raw().y - p.app.ui.rect(all[1]).raw().y;
	let y = line.center().y + step;
	drag(&mut p, Vec2::new(line.x + 0.5, y), Vec2::new(line.right() - 0.5, y));
	wait(&mut p, STILL);
	let from = text.rfind("Ugyanaz").expect("there");
	assert_eq!(take(&mut p), [event("m", "Ugyanaz a mondat.", from, text.len())]);
}

#[test]
fn a_selection_over_several_nodes_acts_on_the_last_one_offering() {
	let mut p = showing(&[
		offering("a", "First thought here"),
		offering("b", "Second thought here"),
		json!({"id": "c", "k": "md", "p": {"text": "Third thought here"}}),
	]);
	let from = ends(&p, "a", "thought").0;
	let to = ends(&p, "c", "Third").1;
	drag(&mut p, from, to);
	wait(&mut p, STILL);
	assert_eq!(take(&mut p), [event("b", "Second thought here", 0, 19)]);

	// Ending inside it, dragged upwards: the part up to there.
	let from = ends(&p, "b", "Second").1;
	let to = ends(&p, "a", "thought").0;
	drag(&mut p, from, to);
	wait(&mut p, STILL);
	assert_eq!(take(&mut p), [event("b", "Second", 0, 6)]);
}

#[test]
fn code_and_tables_send_what_they_show_and_its_source() {
	let text = "Run\n\n```sh\necho one\necho two\n```\n\n| a | b |\n|---|---|\n| left | right |\n";
	let mut p = showing(&[offering("m", text)]);
	let from = ends(&p, "m", "Run").0;
	let to = ends(&p, "m", "left").1;
	drag(&mut p, from, to);
	wait(&mut p, STILL);
	let sent = take(&mut p);
	assert_eq!(sent.len(), 1);
	let value = &sent[0]["value"];
	assert_eq!(value["from"], 0);
	assert_eq!(value["to"], text.find("left").expect("there") + 4);
	let shown = stencil_ui::input::selection_text(&p.app.ui);
	assert_eq!(value["text"], shown.as_str(), "as a copy reads it");
	assert!(shown.contains("echo one\necho two"), "{shown:?}");
}

#[test]
fn a_badge_never_covers_the_words_that_follow_and_stays_in_the_pane() {
	for width in [800.0, 240.0] {
		let mut p = Pane::new();
		p.app.ui.set_viewport(width, 600.0, 1.0);
		let text = "Alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi.";
		p.main(&[offering("m", &format!("{text}\n\n{text}"))]);
		for (words, rest) in [("Alpha", " beta"), ("gamma", " delta"), ("lambda mu", " nu")] {
			select(&mut p, "m", words);
			let badge = p.app.ui.rect(badges(&p)[0]).raw();
			assert!(badge.x >= 0.0 && badge.right() <= width, "{words}: {badge:?} in {width}");
			let end = *boxes(&p, "m", words).last().expect("a line");
			assert!((badge.center().x - end.right()).abs() < 40.0, "{words}: near its end");
			for next in boxes(&p, "m", rest) {
				let over = badge.x < next.right()
					&& badge.right() > next.x
					&& badge.y < next.bottom() - 2.0
					&& badge.bottom() > next.y + 2.0;
				assert!(!over || next.y > end.y + 2.0, "{words}: {badge:?} covers {next:?}");
			}
		}
		// Nothing follows on the line: beside it.
		select(&mut p, "m", "xi.");
		let badge = p.app.ui.rect(badges(&p)[0]).raw();
		let end = boxes(&p, "m", "xi.")[0];
		if end.right() + badge.w + 8.0 < width {
			assert!(badge.x > end.right() && badge.y < end.bottom(), "{badge:?} by {end:?}");
		}
	}
}

#[test]
fn text_streaming_in_below_keeps_the_badge_and_its_range() {
	let mut p = showing(&[offering("m", "First paragraph.\n\nSecond")]);
	select(&mut p, "m", "First paragraph.");
	let badge = badges(&p)[0];
	p.frame(json!([["append", "m", " one goes on\n\nThird"]]));
	p.sync();
	wait(&mut p, STILL);
	assert_eq!(badges(&p), [badge], "the same badge");
	assert_eq!(take(&mut p), [event("m", "First paragraph.", 0, 16)]);
}

#[test]
fn an_action_without_a_name_or_label_is_none_and_one_without_an_icon_says_its_label() {
	let node = |action: Value| json!({"id": "m", "k": "md", "p": {"text": "One two three", "selection_action": action}});
	for bad in [
		json!({"act": "expand"}),
		json!({"act": "", "label": "Expand"}),
		json!({"act": "a=b", "label": "Expand"}),
		json!({"act": "expand", "label": "  "}),
		json!("expand"),
	] {
		let mut p = showing(&[node(bad.clone())]);
		select(&mut p, "m", "two");
		assert!(badges(&p).is_empty(), "{bad}");
	}
	let mut p = showing(&[node(json!({"act": "expand", "label": "Expand", "icon": "no-such"}))]);
	select(&mut p, "m", "two");
	assert_eq!(p.app.ui.text_content(badges(&p)[0]), "Expand");
}

#[test]
fn a_finger_selection_offers_the_action_once_the_finger_lifts() {
	let mut p = showing(&[offering("m", "One two three four")]);
	let at = boxes(&p, "m", "two")[0].center();
	p.hold_at(at);
	p.sync();
	wait(&mut p, STILL);
	assert!(badges(&p).is_empty(), "the finger is down");
	p.lift(at);
	p.sync();
	wait(&mut p, STILL);
	let badge = badges(&p)[0];
	let at = p.app.ui.rect(badge).raw().center();
	p.events();
	p.tap_at(at);
	p.sync();
	assert_eq!(p.events(), [event("m", "two", 4, 7)]);
}

#[test]
fn setting_and_clearing_notes_leaves_the_badge() {
	let mut p = showing(&[offering("m", "One two three")]);
	select(&mut p, "m", "two");
	let note = tern_surface::notes::Note { id: "n".into(), ..Default::default() };
	for notes in [vec![note], Vec::new()] {
		p.view.set_notes(&mut p.app.ui, notes);
		p.sync();
		assert_eq!(badges(&p).len(), 1);
	}
	p.app.ui.clear_selection();
	p.sync();
	assert!(
		p.app
			.ui
			.query_all(".sf-notes")
			.expect("selector")
			.is_empty()
	);
}

#[test]
fn a_badge_at_the_top_of_a_scrolled_pane_stands_below_its_line() {
	let text = (0..40)
		.map(|i| format!("Paragraph number {i} here"))
		.collect::<Vec<_>>()
		.join("\n\n");
	let mut p = showing(&[offering("m", &text)]);
	p.clip(200.0);
	let line = boxes(&p, "m", "Paragraph number 20")[0];
	p.scroll_to(line.y);
	p.sync();
	select(&mut p, "m", "Paragraph number 20");
	let host = p.app.ui.rect(p.host).raw();
	let end = boxes(&p, "m", "Paragraph number 20")[0];
	assert!((end.y - host.y).abs() < 2.0, "at the top: {end:?} in {host:?}");
	let badge = p.app.ui.rect(badges(&p)[0]).raw();
	assert!(badge.y >= end.bottom() - 1.0, "{badge:?} under {end:?}");
}

#[test]
fn the_focused_badge_answers_enter() {
	let mut p = showing(&[offering("m", "One two three")]);
	select(&mut p, "m", "two");
	p.events();
	let badge = badges(&p)[0];
	p.app.ui.focus(badge);
	p.key(stencil_ui::Key::Enter);
	p.sync();
	assert_eq!(p.events(), [event("m", "two", 4, 7)]);
}
