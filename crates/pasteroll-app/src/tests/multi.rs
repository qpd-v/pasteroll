//! Choosing several clips with Ctrl+click and pasting or copying them together (Complete mode).

use super::*;
use pasteroll_core::config::UiMode;

const CTRL: Modifiers = Modifiers { ctrl: true, shift: false, alt: false };
const CTRL_SHIFT: Modifiers = Modifiers { ctrl: true, shift: true, alt: false };

impl H {
    /// The middle of row `i` of the carousel, in pixels.
    fn row_point(&mut self, i: usize) -> (f32, f32) {
        let vm = self.vm();
        let size = self.p.window();
        let g = pasteroll_render::geometry(&vm, (size.0 as f32, size.1 as f32), 1.0);
        let r = g.rows[i].expect("that row is on show");
        (r.x + r.w / 2.0, r.y + r.h / 2.0)
    }

    /// A click on row `i` with `mods` held.
    fn click_row(&mut self, i: usize, mods: Modifiers) {
        let at = self.row_point(i);
        self.p.mods = mods;
        self.mouse(MouseKind::Down, at);
        self.mouse(MouseKind::Up, at);
        self.p.mods = Modifiers::default();
    }

    fn right_click_row(&mut self, i: usize) {
        let at = self.row_point(i);
        self.mouse(MouseKind::RightDown, at);
    }

    /// Which rows are chosen.
    fn chosen(&mut self) -> Vec<usize> {
        let vm = self.vm();
        (0..vm.rows.len()).filter(|i| vm.picked.get(*i).copied().unwrap_or(false)).collect()
    }

    /// Clicks the window in front, which pastes.
    fn click_to_paste(&mut self, g: u64) {
        self.click_window(g, Modifiers::default());
    }

    fn footer(&mut self) -> String {
        self.vm().footer
    }
}

fn four() -> H {
    // d is the newest, so row 0 is d, then c, b and a
    H::new(&[Clip::Text("a"), Clip::Text("b"), Clip::Text("c"), Clip::Text("d")])
}

impl H {
    fn click_batch_menu_item(&mut self, name: &str) {
        self.right_click_row(0);
        let vm = self.vm();
        let index = vm.menu.as_ref().unwrap().items.iter().position(|item| item == name)
            .expect("the batch action is available");
        let (w, h) = self.p.window();
        let geometry = pasteroll_render::geometry(&vm, (w as f32, h as f32), 1.0);
        self.click_at(geometry.menu_items[index]);
    }

    fn send_two_text_clips(&mut self) {
        let generation = self.open();
        self.key_ev(generation, Key::CtrlM);
        self.click_row(0, Modifiers::default());
        self.click_row(1, Modifiers::default());
        self.enter(generation);
        assert_eq!(self.p.pastes.len(), 1);
    }
}

#[test]
fn replay_sends_the_last_batch_to_the_new_destination() {
    let mut h = four();
    h.send_two_text_clips();
    h.p.foreground = Some(target(2, "editor.exe"));
    h.p.current = 2;
    h.open();
    h.click_batch_menu_item("Replay last batch");
    assert_eq!(h.pasted_texts(), ["d\nc", "d\nc"]);
    assert_eq!(h.p.pastes.len(), 2);
    assert!(!h.c.is_open());
}

#[test]
fn replay_edit_replaces_text_and_keeps_the_other_clips() {
    let mut h = four();
    h.send_two_text_clips();
    h.c.store().borrow_mut().add_text("revised prompt", h.p.secs + 3).unwrap();
    h.open();
    h.click_batch_menu_item("Edit last batch...");
    let card = h.card_geometry();
    h.click_at(card.copy);
    assert!(h.card().unwrap().preview.contains("revised prompt"));
    let card = h.card_geometry();
    h.click_at(card.paste);
    assert_eq!(h.p.pastes.len(), 1, "choosing the replacement only edits the draft");
    let card = h.card_geometry();
    h.click_at(card.paste);
    assert_eq!(h.pasted_texts(), ["d\nc", "revised prompt\nc"]);
}

#[test]
fn replay_missing_clip_requires_an_edit_and_cancel_leaves_the_batch_available() {
    let mut h = four();
    let original = h.c.store().borrow().recent_text_ids(4).unwrap()[1];
    h.send_two_text_clips();
    h.c.store().borrow_mut().trash(original, h.p.secs).unwrap();
    let generation = h.open();
    h.click_batch_menu_item("Replay last batch");
    assert!(h.card().unwrap().preview.contains("Unavailable clip"));
    assert_eq!(h.p.pastes.len(), 1);
    h.key_ev(generation, Key::Escape);
    assert!(h.card().is_none());
    h.c.store().borrow_mut().restore(original).unwrap();
    h.click_batch_menu_item("Replay last batch");
    assert_eq!(h.pasted_texts(), ["d\nc", "d\nc"]);
}

#[test]
fn replay_is_forgotten_when_history_is_cleared_even_if_original_clips_survive() {
    let mut h = four();
    let store = h.c.store();
    let ids = store.borrow().recent_text_ids(2).unwrap();
    for id in ids {
        store.borrow_mut().set_pinned(id, true).unwrap();
    }
    h.send_two_text_clips();
    store.borrow_mut().clear(true).unwrap();
    h.open();
    h.right_click_row(0);
    assert!(!h.vm().menu.unwrap().items.iter().any(|item| item.contains("last batch")));
}

#[test]
fn replay_edit_keeps_mixed_attachments_and_stops_on_focus_change() {
    let mut h = H::new(&[Clip::Color(10), Clip::Color(200), Clip::Text("original prompt")]);
    h.p.staged_paste_supported = true;
    h.p.desktop = Some(h.dir.clone());
    let generation = h.open();
    h.key_ev(generation, Key::CtrlM);
    for row in 0..3 {
        h.click_row(row, Modifiers::default());
    }
    h.enter(generation);
    h.wait_for(|h| h.p.pastes.len() == 1);
    h.p.now_ms += 500;
    h.send(Event::Tick);
    let original_files = match &h.p.clipboard[1] {
        Payload::Files(files) => files.clone(),
        _ => panic!("expected two attachments"),
    };
    assert_eq!(original_files.len(), 2);

    h.c.store().borrow_mut().add_text("revised prompt", h.p.secs + 4).unwrap();
    h.open();
    h.click_batch_menu_item("Edit last batch...");
    let card = h.card_geometry();
    h.click_at(card.copy);
    let card = h.card_geometry();
    h.click_at(card.paste);
    let card = h.card_geometry();
    h.click_at(card.paste);
    h.wait_for(|h| h.p.pastes.len() == 3);
    assert_eq!(h.pasted_texts(), ["original prompt", "revised prompt"]);
    h.p.current = 2;
    h.p.now_ms += 500;
    h.send(Event::Tick);
    assert_eq!(h.p.pastes.len(), 3, "the attachments must not follow focus");

    h.p.foreground = Some(target(2, "editor.exe"));
    h.open();
    h.click_batch_menu_item("Replay last batch");
    h.wait_for(|h| h.p.pastes.len() == 4);
    assert_eq!(h.pasted_texts().last().unwrap(), "original prompt");
    h.p.now_ms += 500;
    h.send(Event::Tick);
    let Payload::Files(files) = &h.p.clipboard[4] else { panic!("expected attachments") };
    assert_eq!(files.len(), 2);
    for (first, replayed) in original_files.iter().zip(files) {
        assert_eq!(std::fs::read(first).unwrap(), std::fs::read(replayed).unwrap());
    }
}

#[test]
fn antigravity_gets_the_text_and_each_native_image_and_history_keeps_the_batch() {
    let mut h = H::new(&[Clip::Color(10), Clip::Color(120), Clip::Text("first"), Clip::Text("second")]);
    h.p.foreground = Some(target(1, "Antigravity.exe"));
    h.p.staged_paste_supported = true;
    h.p.desktop = Some(h.dir.clone());
    let generation = h.open();
    h.key_ev(generation, Key::CtrlM);
    for row in 0..4 {
        h.click_row(row, Modifiers::default());
    }
    h.enter(generation);
    h.wait_for(|h| h.p.pastes.len() == 1);
    assert_eq!(h.pasted_texts(), ["second\nfirst"]);
    for expected in [120, 10] {
        h.p.now_ms += 500;
        h.send(Event::Tick);
        let Some(Payload::Image(bytes)) = h.p.clipboard.last() else { panic!("native image expected") };
        assert_eq!(pasteroll_core::image::decode_png(bytes).unwrap().pixels[0], expected);
    }
    assert_eq!(h.p.pastes.len(), 3);
    h.open();
    let vm = h.vm();
    assert_eq!(vm.rows[0].title, "Batch · 4 clips");
    let pasteroll_render::Body::Batch { text, images } = vm.body else { panic!("batch preview expected") };
    assert_eq!(images.len(), 2);
    assert_eq!(text, "second\nfirst");
}

#[test]
fn saved_batch_click_pastes_full_images_and_text_after_source_clips_are_removed() {
    for exe in ["Antigravity.exe", "codex.exe"] {
        let (mut h, _) = H::window_session(
            &[Clip::Gradient(800, 400), Clip::Color(62), Clip::Text("caption")], exe,
        );
        h.p.staged_paste_supported = true;
        let store = h.c.store();
        let ids: Vec<_> = store.borrow().search_rows().unwrap().into_iter().map(|row| row.id).collect();
        let batch = store.borrow_mut().add_batch(&ids, "caption", h.p.secs + 1).unwrap();
        for id in ids { store.borrow_mut().delete(id).unwrap(); }
        let generation = h.open();
        assert_eq!(h.c.current_id(), Some(batch));
        h.click_to_paste(generation);
        h.wait_for(|h| !h.p.pastes.is_empty());
        assert_eq!(h.pasted_texts(), ["caption"]);
        for _ in 0..2 {
            h.p.now_ms += 500;
            h.send(Event::Tick);
        }
        let pngs: Vec<Vec<u8>> = h.p.clipboard.iter().skip(1).flat_map(|payload| match payload {
            Payload::Image(bytes) => vec![bytes.clone()],
            Payload::Files(paths) => paths.iter().map(|p| std::fs::read(p).unwrap()).collect(),
            _ => panic!("expected images in the target's paste format"),
        }).collect();
        assert_eq!(pngs.len(), 2);
        assert_eq!(pasteroll_core::image::decode_png(&pngs[0]).unwrap().pixels[0], 62);
        let gradient = pasteroll_core::image::decode_png(&pngs[1]).unwrap();
        assert_eq!((gradient.width, gradient.height), (800, 400));
        assert_eq!(store.borrow().count().unwrap(), 1, "pasting a saved batch must not create another batch");
    }
}

#[test]
fn ctrl_click_chooses_a_clip_and_again_takes_it_out() {
    let mut h = four();
    h.open();
    assert!(h.chosen().is_empty());
    h.click_row(2, CTRL);
    assert_eq!(h.chosen(), vec![2]);
    assert!(h.footer().starts_with("1 chosen"), "{}", h.footer());
    h.click_row(1, CTRL);
    assert_eq!(h.chosen(), vec![1, 2]);
    assert!(h.footer().starts_with("2 chosen"), "{}", h.footer());
    h.click_row(2, CTRL);
    assert_eq!(h.chosen(), vec![1]);
    h.click_row(1, CTRL);
    assert!(h.chosen().is_empty());
    assert!(!h.footer().contains("chosen"), "{}", h.footer());
}

#[test]
fn ctrl_clicking_the_clip_that_is_shown_chooses_it_too() {
    let mut h = four();
    h.open();
    h.click_row(0, CTRL);
    assert_eq!(h.chosen(), vec![0]);
}

#[test]
fn ctrl_click_on_an_image_clip_opens_the_image_editor() {
    let (mut h, _) = H::desktop_session(&[Clip::Text("text"), Clip::Color(10)]);
    h.open();
    h.click_row(0, CTRL);
    assert!(h.c.editor_is_open(), "an image clip opens Advanced Image Paste");
    assert!(h.chosen().is_empty(), "the image is not chosen for text multi-paste");
    assert!(h.c.is_open(), "the carousel stays behind the editor");
}

#[test]
fn ctrl_click_on_an_image_row_makes_it_current_before_opening_the_editor() {
    let (mut h, _) = H::desktop_session(&[Clip::Color(10), Clip::Text("text")]);
    h.open();
    h.click_row(1, CTRL);
    assert!(h.c.editor_is_open(), "the image row opens Advanced Image Paste");
    assert!(h.chosen().is_empty());
}

#[test]
fn a_plain_click_still_moves_to_the_clip_and_keeps_the_choice() {
    let mut h = four();
    h.open();
    h.click_row(1, CTRL);
    h.click_row(2, Modifiers::default());
    assert_eq!(newest_text(&mut h), "b", "the click moved there");
    assert_eq!(h.p.pastes.len(), 0);
    let vm = h.vm();
    assert_eq!(vm.picked.iter().filter(|p| **p).count(), 1, "the choice is kept");
}

#[test]
fn ctrl_shift_click_chooses_everything_from_the_last_choice_to_the_click() {
    let mut h = four();
    let g = h.open();
    h.click_row(1, CTRL); // c
    h.click_row(3, CTRL_SHIFT); // down to a
    assert_eq!(h.chosen(), vec![1, 2, 3]);
    h.click_to_paste(g);
    assert_eq!(h.pasted_texts(), vec!["c\nb\na"], "in the order walked from the first");
}

#[test]
fn a_range_walked_upwards_is_in_the_order_walked() {
    let mut h = four();
    let g = h.open();
    h.click_row(3, CTRL); // a
    h.click_row(1, CTRL_SHIFT); // up to c
    h.click_to_paste(g);
    assert_eq!(h.pasted_texts(), vec!["a\nb\nc"]);
}

#[test]
fn a_range_with_no_start_is_just_one_click() {
    let mut h = four();
    h.open();
    h.click_row(2, CTRL_SHIFT);
    assert_eq!(h.chosen(), vec![2]);
}

#[test]
fn the_clips_are_pasted_one_per_line_in_the_order_they_were_chosen() {
    let mut h = four();
    let g = h.open();
    h.click_row(3, CTRL); // a
    h.click_row(0, CTRL); // d
    h.click_row(2, CTRL); // b
    h.click_to_paste(g);
    assert_eq!(h.pasted_texts(), vec!["a\nd\nb"]);
    assert_eq!(h.p.pastes.len(), 1, "one paste, not three");
    assert!(!h.c.is_open());
}

#[test]
fn enter_pastes_the_chosen_clips_too() {
    let mut h = four();
    let g = h.open();
    h.click_row(1, CTRL);
    h.click_row(2, CTRL);
    h.enter(g);
    assert_eq!(h.pasted_texts(), vec!["c\nb"]);
}

#[test]
fn a_clips_own_line_breaks_do_not_leave_blank_lines() {
    let mut h = H::new(&[Clip::Text("one\r\n"), Clip::Text("two\n\n"), Clip::Text("three")]);
    let g = h.open();
    h.click_row(2, CTRL);
    h.click_row(1, CTRL);
    h.click_row(0, CTRL);
    h.click_to_paste(g);
    assert_eq!(h.pasted_texts(), vec!["one\ntwo\nthree"]);
}

#[test]
fn a_files_clip_gives_one_path_per_line() {
    let mut h = H::new(&[Clip::Files(&["C:\\a\\x.txt", "C:\\a\\y.txt"]), Clip::Text("note")]);
    let g = h.open();
    h.click_row(1, CTRL);
    h.click_row(0, CTRL);
    h.click_to_paste(g);
    assert_eq!(h.pasted_texts(), vec!["C:\\a\\x.txt\nC:\\a\\y.txt\nnote"]);
}

#[test]
fn mixed_image_and_text_batch_is_explicitly_refused() {
    let mut h = H::new(&[Clip::Text("first"), Clip::Image, Clip::Text("last")]);
    let g = h.open();
    h.click_multi_button();
    for i in [2, 1, 0] {
        h.click_row(i, Modifiers::default());
    }
    h.click_to_paste(g);
    assert!(h.pasted_texts().is_empty());
    assert!(h.footer().contains("Mixed image/text"));
    assert!(h.p.clipboard.iter().all(|p| matches!(p, Payload::Text(_))));
}

#[test]
fn multiple_pictures_arrive_in_one_paste_in_selection_order() {
    let mut h = H::new(&[Clip::Color(10), Clip::Color(200), Clip::Text("t")]);
    h.p.desktop=Some(h.dir.clone());
    let g = h.open();
    h.click_multi_button();
    h.click_row(1, Modifiers::default());
    h.click_row(2, CTRL);
    assert!(!h.c.editor_is_open());
    h.enter(g);
    h.wait_for(|h| !h.p.clipboard.is_empty());
    let Payload::Images{paths,html,..}=&h.p.clipboard[0] else{panic!("image batch expected")};
    assert_eq!(paths.len(),2);
    for (p,color) in paths.iter().zip([200,10]) {
        let img=pasteroll_core::image::decode_png(&std::fs::read(p).unwrap()).unwrap();
        assert_eq!(img.pixels[0],color);
    }
    assert_eq!(html.matches("<img ").count(),2);
    assert!(html.contains("data:image/png;base64,"));
    assert_eq!(h.p.pastes.len(),1);
    assert!(!h.c.is_open());
    assert!(paths.iter().all(|p|std::path::Path::new(p).exists()),"files survive session close");
}

#[test]
fn one_chosen_picture_is_pasted_as_a_picture() {
    let mut h = H::new(&[Clip::Text("t"), Clip::Color(10)]);
    let g = h.open();
    h.click_multi_button();
    h.click_row(0, Modifiers::default());
    h.click_to_paste(g);
    assert!(matches!(h.p.clipboard.as_slice(), [Payload::Image(_)]));
    assert_eq!(h.p.pastes.len(), 1);
}

#[test]
fn one_chosen_clip_that_is_not_the_one_shown_is_the_one_pasted() {
    let mut h = four();
    let g = h.open();
    h.click_row(3, CTRL); // a, while d is shown
    h.click_to_paste(g);
    assert_eq!(h.pasted_texts(), vec!["a"]);
}

#[test]
fn ctrl_c_copies_the_chosen_clips_and_pastes_nothing() {
    let mut h = four();
    let g = h.open();
    h.click_row(1, CTRL);
    h.click_row(3, CTRL);
    h.send(Event::Key(Key::CtrlC, g));
    assert_eq!(h.pasted_texts(), vec!["c\na"]);
    assert!(h.p.pastes.is_empty(), "nothing is pasted anywhere");
    assert!(!h.c.is_open(), "the carousel closes");
    // the person is told, where the carousel was
    assert!(matches!(h.vm().body, pasteroll_render::Body::Message(ref m) if m == "Copied 2 clips"));
    assert_eq!(h.c.store().borrow().count().unwrap(), 5, "the copy is kept once, as one multi-paste entry");
}

#[test]
fn ctrl_c_with_nothing_chosen_copies_the_clip_that_is_shown() {
    let mut h = four();
    let g = h.open();
    h.send(Event::Key(Key::CtrlC, g));
    assert_eq!(h.pasted_texts(), vec!["d"]);
    assert!(h.p.pastes.is_empty() && !h.c.is_open());
}

#[test]
fn ctrl_c_on_a_picture_copies_the_picture() {
    let mut h = H::new(&[Clip::Color(10)]);
    let g = h.open();
    h.send(Event::Key(Key::CtrlC, g));
    assert!(matches!(h.p.clipboard.as_slice(), [Payload::Image(_)]));
}

#[test]
fn escape_forgets_the_choice_first_and_closes_the_next_time() {
    let mut h = four();
    let g = h.open();
    h.click_row(1, CTRL);
    h.send(Event::Key(Key::Escape, g));
    assert!(h.c.is_open());
    assert!(h.chosen().is_empty());
    h.send(Event::Key(Key::Escape, g));
    assert!(!h.c.is_open());
}

#[test]
fn a_deleted_clip_leaves_the_choice() {
    let mut h = four();
    let g = h.open();
    h.click_row(0, CTRL); // d, the one shown
    h.click_row(2, CTRL);
    h.send(Event::Key(Key::Delete, g));
    let vm = h.vm();
    assert_eq!(vm.picked.iter().filter(|p| **p).count(), 1, "only b is still chosen");
    h.click_to_paste(g);
    assert_eq!(h.pasted_texts(), vec!["b"]);
}

#[test]
fn many_lines_into_a_terminal_ask_first() {
    let mut h = four();
    h.p.foreground = Some(target(1, "windowsterminal.exe"));
    let g = h.open();
    h.click_row(0, CTRL);
    h.click_row(1, CTRL);
    h.enter(g);
    assert!(h.p.pastes.is_empty(), "a second Enter is needed");
    assert!(h.footer().contains("terminal"), "{}", h.footer());
    h.enter(g);
    assert_eq!(h.pasted_texts(), vec!["d\nc"]);
}

#[test]
fn changing_what_is_chosen_asks_again_before_a_terminal_paste() {
    let mut h = four();
    h.p.foreground = Some(target(1, "windowsterminal.exe"));
    let g = h.open();
    h.click_row(0, CTRL);
    h.click_row(1, CTRL);
    h.enter(g);
    assert!(h.footer().contains("terminal"), "{}", h.footer());
    // one more clip is chosen: the warning no longer describes what would be pasted
    h.click_row(2, CTRL);
    assert!(!h.footer().contains("terminal"), "{}", h.footer());
    h.enter(g);
    assert!(h.p.pastes.is_empty(), "it asks again instead of pasting");
    assert!(h.footer().contains("terminal"), "{}", h.footer());
    h.right_click_row(1); // chosen already: keeps the choice and withdraws the warning
    assert!(!h.footer().contains("terminal"), "{}", h.footer());
    h.enter(g);
    assert!(h.p.pastes.is_empty());
}

#[test]
fn no_bloat_has_no_choosing() {
    let mut h = four();
    h.c.init_ui_mode(UiMode::NoBloat);
    h.p.mode = UiMode::NoBloat;
    let g = h.open();
    h.p.mods = CTRL;
    let at = (200.0, 120.0);
    h.mouse(MouseKind::Down, at);
    h.mouse(MouseKind::Up, at);
    h.p.mods = Modifiers::default();
    assert!(h.chosen().is_empty());
    h.mouse(MouseKind::RightDown, at);
    assert!(h.vm().menu.is_none());
    h.click_to_paste(g);
    assert_eq!(h.pasted_texts(), vec!["d"], "the plain paste is as it always was");
}

// ---------------------------------------------------------------- the right-click menu

#[test]
fn a_right_click_opens_the_menu_for_that_clip_without_choosing_it() {
    let mut h = four();
    h.open();
    h.right_click_row(2);
    assert!(h.chosen().is_empty(), "no multiple-paste look: the clip is not chosen");
    assert_eq!(h.vm().collapse, 0.0, "the card stays tall");
    let menu = h.vm().menu.expect("a menu");
    assert_eq!(menu.items, vec!["Copy", "Save as...", "Share with agent...", "Move to roll >"], "nothing is chosen, so nothing to clear");
}

#[test]
fn the_menu_acts_on_the_clip_it_was_opened_on_and_leaves_the_choice_alone() {
    let mut h = four();
    h.open();
    h.click_row(1, CTRL);
    h.right_click_row(3); // a clip that is not among the chosen
    assert_eq!(h.chosen(), vec![1]);
    let menu = h.vm().menu.expect("a menu");
    assert_eq!(menu.items, vec!["Copy", "Save as...", "Clear selection", "Share with agent...", "Move to roll >"]);
    let vm = h.vm();
    let size = h.p.window();
    let g = pasteroll_render::geometry(&vm, (size.0 as f32, size.1 as f32), 1.0);
    let item = g.menu_items[0];
    h.mouse(MouseKind::Down, (item.x + 5.0, item.y + 5.0));
    assert_eq!(h.pasted_texts(), vec!["a"], "only the clip that was right-clicked");
}

#[test]
fn a_right_click_on_a_chosen_clip_keeps_the_whole_choice() {
    let mut h = four();
    h.open();
    h.click_row(1, CTRL);
    h.click_row(2, CTRL);
    h.right_click_row(2);
    assert_eq!(h.chosen(), vec![1, 2]);
    assert_eq!(h.vm().menu.expect("a menu").items[0], "Copy 2 clips");
    assert!(!h.vm().menu.unwrap().items.iter().any(|i| i == "Save as..."), "several clips cannot be one file");
}

#[test]
fn save_as_in_the_menu_saves_the_clip_it_was_opened_on() {
    let mut h = four();
    let dir = h.dir.join("menu-save");
    std::fs::create_dir_all(&dir).unwrap();
    h.p.save_choice = SaveChoice::Path(dir.join("clip.txt"));
    h.open();
    h.right_click_row(2);
    let vm = h.vm();
    let size = h.p.window();
    let g = pasteroll_render::geometry(&vm, (size.0 as f32, size.1 as f32), 1.0);
    let item = g.menu_items[1];
    h.mouse(MouseKind::Down, (item.x + 5.0, item.y + 5.0));
    assert_eq!(std::fs::read_to_string(dir.join("clip.txt")).unwrap(), "b");
    assert!(h.vm().menu.is_none());
}

#[test]
fn choosing_copy_in_the_menu_copies_and_closes() {
    let mut h = four();
    h.open();
    h.click_row(1, CTRL);
    h.click_row(2, CTRL);
    h.right_click_row(2);
    let vm = h.vm();
    let size = h.p.window();
    let g = pasteroll_render::geometry(&vm, (size.0 as f32, size.1 as f32), 1.0);
    let item = g.menu_items[0];
    h.mouse(MouseKind::Down, (item.x + 5.0, item.y + 5.0));
    assert_eq!(h.pasted_texts(), vec!["c\nb"]);
    assert!(h.p.pastes.is_empty() && !h.c.is_open());
}

#[test]
fn clear_selection_in_the_menu_forgets_the_choice() {
    let mut h = four();
    h.open();
    h.click_row(1, CTRL);
    h.right_click_row(1);
    let vm = h.vm();
    let size = h.p.window();
    let g = pasteroll_render::geometry(&vm, (size.0 as f32, size.1 as f32), 1.0);
    let item = g.menu_items[2];
    h.mouse(MouseKind::Down, (item.x + 5.0, item.y + 5.0));
    assert!(h.chosen().is_empty());
    assert!(h.vm().menu.is_none());
    assert!(h.c.is_open());
}

#[test]
fn a_click_elsewhere_only_closes_the_menu() {
    let mut h = four();
    h.open();
    h.click_row(1, CTRL);
    h.right_click_row(1);
    assert!(h.vm().menu.is_some());
    let at = h.row_point(3);
    h.mouse(MouseKind::Down, at);
    assert!(h.vm().menu.is_none(), "closed");
    assert_eq!(newest_text(&mut h), "d", "and the click did nothing else");
    assert_eq!(h.chosen(), vec![1], "the choice stays");
}

#[test]
fn escape_closes_the_menu_without_forgetting_the_choice() {
    let mut h = four();
    let g = h.open();
    h.click_row(1, CTRL);
    h.right_click_row(1);
    h.send(Event::Key(Key::Escape, g));
    assert!(h.vm().menu.is_none());
    assert_eq!(h.chosen(), vec![1]);
    assert!(h.c.is_open());
}

#[test]
fn the_menu_lights_up_the_entry_under_the_pointer() {
    let mut h = four();
    h.open();
    h.right_click_row(1);
    let vm = h.vm();
    let size = h.p.window();
    let g = pasteroll_render::geometry(&vm, (size.0 as f32, size.1 as f32), 1.0);
    let item = g.menu_items[1];
    h.mouse(MouseKind::Move, (item.x + 5.0, item.y + 5.0));
    assert_eq!(h.vm().menu.unwrap().hover, Some(1));
    h.mouse(MouseKind::Move, (2.0, 2.0));
    assert_eq!(h.vm().menu.unwrap().hover, None);
}

#[test]
fn the_choice_does_not_survive_the_session() {
    let mut h = four();
    let g = h.open();
    h.click_row(1, CTRL);
    h.send(Event::Key(Key::Escape, g));
    h.send(Event::Key(Key::Escape, g));
    assert!(!h.c.is_open());
    h.open();
    assert!(h.chosen().is_empty());
}

impl H {
    /// A click on the Multi-paste button.
    fn click_multi_button(&mut self) {
        let vm = self.vm();
        let size = self.p.window();
        let b = pasteroll_render::geometry(&vm, (size.0 as f32, size.1 as f32), 1.0).multi_button;
        let at = (b.x + b.w / 2.0, b.y + b.h / 2.0);
        self.mouse(MouseKind::Down, at);
        self.mouse(MouseKind::Up, at);
    }
}

#[test]
fn the_multi_paste_button_makes_plain_clicks_choose_clips() {
    let mut h = four();
    let g = h.open();
    assert!(!h.vm().multi_mode);
    h.click_multi_button();
    assert!(h.vm().multi_mode);
    assert!(h.footer().starts_with("Multi-paste"), "{}", h.footer());
    h.click_row(1, Modifiers::default());
    h.click_row(3, Modifiers::default());
    h.click_row(2, Modifiers::default());
    assert_eq!(h.chosen(), vec![1, 2, 3]);
    assert_eq!(newest_text(&mut h), "d", "the carousel did not move");
    assert_eq!(h.p.pastes.len(), 0, "choosing pastes nothing");
    h.click_to_paste(g);
    assert_eq!(h.pasted_texts(), vec!["c\na\nb"], "in the order clicked");
}

#[test]
fn shift_click_chooses_a_range_while_multi_paste_is_on() {
    let mut h = four();
    let g = h.open();
    h.click_multi_button();
    h.click_row(1, Modifiers::default());
    h.click_row(3, Modifiers { ctrl: false, shift: true, alt: false });
    assert_eq!(h.chosen(), vec![1, 2, 3]);
    h.click_to_paste(g);
    assert_eq!(h.pasted_texts(), vec!["c\nb\na"]);
}

#[test]
fn the_active_clip_can_be_chosen_by_clicking_it_while_multi_paste_is_on() {
    let mut h = four();
    h.open();
    h.click_multi_button();
    h.click_row(0, Modifiers::default());
    assert_eq!(h.chosen(), vec![0]);
}

#[test]
fn pressing_the_button_again_goes_back_to_plain_clicks_and_keeps_the_choice() {
    let mut h = four();
    h.open();
    h.click_multi_button();
    h.click_row(1, Modifiers::default());
    h.click_multi_button();
    assert!(!h.vm().multi_mode);
    assert_eq!(h.chosen(), vec![1]);
    h.click_row(2, Modifiers::default());
    assert_eq!(newest_text(&mut h), "b", "a plain click moves again");
}

#[test]
fn ctrl_click_still_works_with_multi_paste_on_and_esc_keeps_the_mode() {
    let mut h = four();
    let g = h.open();
    h.click_multi_button();
    h.click_row(1, CTRL);
    h.click_row(2, Modifiers::default());
    assert_eq!(h.chosen(), vec![1, 2]);
    h.send(Event::Key(Key::Escape, g));
    assert!(h.chosen().is_empty());
    assert!(h.vm().multi_mode, "Esc forgets the choice, not the mode");
}

#[test]
fn multi_paste_starts_off_each_time_and_no_bloat_has_no_button() {
    let mut h = four();
    let g = h.open();
    h.click_multi_button();
    h.send(Event::Key(Key::Escape, g)); // closes
    h.open();
    assert!(!h.vm().multi_mode);
    let vm = h.vm();
    let size = h.p.window();
    let g = pasteroll_render::geometry(&vm, (size.0 as f32, size.1 as f32), 1.0);
    assert!(g.multi_button.w > 0.0);
    let mut nb = four();
    nb.c.init_ui_mode(UiMode::NoBloat);
    nb.p.mode = UiMode::NoBloat;
    nb.open();
    let vm = nb.vm();
    let size = nb.p.window();
    assert_eq!(pasteroll_render::geometry(&vm, (size.0 as f32, size.1 as f32), 1.0).multi_button.w, 0.0);
}

// ---------------------------------------------------------------- a multi-paste is kept in history

impl H {
    /// Opens the carousel again and returns the badge numbers of its rows (0 = no badge).
    fn badges(&mut self) -> Vec<u32> {
        self.open();
        self.vm().rows.iter().map(|r| r.multi).collect()
    }
}

#[test]
fn a_multi_paste_becomes_a_history_entry_with_a_badge() {
    let mut h = four();
    let g = h.open();
    h.click_row(1, CTRL); // c
    h.click_row(3, CTRL); // a
    h.click_to_paste(g);
    assert_eq!(h.pasted_texts(), vec!["c\na"]);
    h.open();
    let vm = h.vm();
    assert_eq!(vm.rows[vm.active].multi, 2, "the newest entry is the multi-paste");
    assert_eq!(vm.rows[vm.active].title, "c\na");
    assert!(vm.rows[vm.active].meta.starts_with("Multi-paste, 2 clips"), "{}", vm.rows[vm.active].meta);
    assert!(vm.rows.iter().enumerate().all(|(i, r)| i == vm.active || r.multi == 0), "ordinary clips have no badge");
    assert_eq!(newest_text(&mut h), "c\na");
}

#[test]
fn copying_several_clips_is_kept_too() {
    let mut h = four();
    let g = h.open();
    h.click_row(0, CTRL);
    h.click_row(2, CTRL);
    h.send(Event::Key(Key::CtrlC, g));
    assert_eq!(h.badges().iter().filter(|b| **b == 2).count(), 1);
}

#[test]
fn one_clip_is_not_a_multi_paste() {
    let mut h = four();
    let g = h.open();
    h.click_row(2, CTRL);
    h.click_to_paste(g);
    assert!(h.badges().iter().all(|b| *b == 0));
}

#[test]
fn a_multi_paste_is_not_kept_while_recording_is_paused() {
    let mut h = four();
    h.c.set_paused(true);
    let g = h.open();
    h.click_row(1, CTRL);
    h.click_row(2, CTRL);
    h.click_to_paste(g);
    assert_eq!(h.pasted_texts(), vec!["c\nb"], "it is still pasted");
    assert!(h.badges().iter().all(|b| *b == 0), "but not recorded");
}

#[test]
fn pasting_the_same_clips_again_does_not_add_a_second_entry() {
    let mut h = four();
    let g = h.open();
    h.click_row(1, CTRL); // c
    h.click_row(2, CTRL); // b
    h.click_to_paste(g);
    // the multi-paste is now the first row, so c and b are one row further down
    let g = h.open();
    h.click_row(2, CTRL);
    h.click_row(3, CTRL);
    h.click_to_paste(g);
    assert_eq!(h.pasted_texts(), vec!["c
b", "c
b"]);
    assert_eq!(h.badges().iter().filter(|b| **b == 2).count(), 1);
    assert_eq!(h.c.store().borrow().count().unwrap(), 5);
}

// ---------------------------------------------------------------- the keyboard

impl H {
    fn key_ev(&mut self, g: u64, k: Key) {
        self.send(Event::Key(k, g));
    }

    /// Clicks where to paste and returns what was pasted so far.
    fn pasted_after_click(&mut self, g: u64) -> Vec<String> {
        self.click_to_paste(g);
        self.pasted_texts()
    }
}

#[test]
fn ctrl_m_turns_multi_paste_on_and_off() {
    let mut h = four();
    let g = h.open();
    assert!(!h.vm().multi_mode);
    h.key_ev(g, Key::CtrlM);
    assert!(h.vm().multi_mode);
    assert!(h.footer().starts_with("Multi-paste"), "{}", h.footer());
    h.key_ev(g, Key::CtrlM);
    assert!(!h.vm().multi_mode);
}

#[test]
fn ctrl_m_does_nothing_in_no_bloat() {
    let mut h = four();
    h.c.init_ui_mode(UiMode::NoBloat);
    h.p.mode = UiMode::NoBloat;
    let g = h.open();
    h.key_ev(g, Key::CtrlM);
    assert!(!h.vm().multi_mode);
}

#[test]
fn ctrl_a_chooses_every_clip_in_the_list() {
    let mut h = four();
    let g = h.open();
    h.key_ev(g, Key::CtrlA);
    assert_eq!(h.chosen(), vec![0, 1, 2, 3]);
    assert!(h.footer().starts_with("4 chosen"), "{}", h.footer());
    assert_eq!(h.pasted_after_click(g), vec!["d\nc\nb\na"]);
}

#[test]
fn ctrl_a_follows_the_search() {
    let mut h = H::new(&[Clip::Text("apple one"), Clip::Text("pear"), Clip::Text("apple two")]);
    let g = h.open();
    type_text(&mut h, g, "apple");
    h.key_ev(g, Key::CtrlA);
    assert_eq!(h.pasted_after_click(g), vec!["apple two\napple one"], "only what matches the search");
}

#[test]
fn shift_down_chooses_the_clip_shown_and_each_one_it_walks_to() {
    let mut h = four();
    let g = h.open();
    h.key_ev(g, Key::CtrlM);
    h.key_ev(g, Key::ShiftDown);
    h.key_ev(g, Key::ShiftDown);
    assert_eq!(newest_text(&mut h), "b", "the carousel moved with the keys");
    assert_eq!(h.pasted_after_click(g), vec!["d\nc\nb"]);
}

#[test]
fn walking_back_with_shift_takes_the_clips_out_again() {
    let mut h = four();
    let g = h.open();
    h.key_ev(g, Key::CtrlM);
    h.key_ev(g, Key::ShiftDown);
    h.key_ev(g, Key::ShiftDown);
    h.key_ev(g, Key::ShiftUp);
    assert_eq!(h.pasted_after_click(g), vec!["d\nc"]);
}

#[test]
fn ctrl_down_adds_every_clip_it_lands_on() {
    let mut h = four();
    let g = h.open();
    h.key_ev(g, Key::CtrlM);
    h.key_ev(g, Key::CtrlDown);
    h.key_ev(g, Key::CtrlDown);
    h.key_ev(g, Key::CtrlUp);
    assert_eq!(h.pasted_after_click(g), vec!["d\nc\nb"], "walking back keeps what was chosen");
}

#[test]
fn without_multi_paste_the_shift_and_ctrl_arrows_are_just_arrows() {
    let mut h = four();
    let g = h.open();
    h.key_ev(g, Key::ShiftDown);
    h.key_ev(g, Key::CtrlDown);
    assert_eq!(newest_text(&mut h), "b");
    assert!(h.chosen().is_empty());
}

#[test]
fn space_chooses_the_shown_clip_but_still_types_into_the_search() {
    let mut h = four();
    let g = h.open();
    h.key_ev(g, Key::CtrlM);
    h.key_ev(g, Key::Char(' '));
    assert_eq!(h.chosen(), vec![0]);
    h.key_ev(g, Key::Char(' '));
    assert!(h.chosen().is_empty(), "again takes it out");
    h.key_ev(g, Key::Char('x'));
    h.key_ev(g, Key::Char(' '));
    assert_eq!(h.c.query(), Some("x "), "with text in the box a space is text");
}

// ---------------------------------------------------------------- the options card

impl H {
    fn card(&mut self) -> Option<pasteroll_render::PanelView> {
        self.vm().panel
    }

    fn card_geometry(&mut self) -> pasteroll_render::PanelGeometry {
        let vm = self.vm();
        let size = self.p.window();
        pasteroll_render::panel_geometry(&vm, (size.0 as f32, size.1 as f32)).expect("the card is open")
    }

    fn click_at(&mut self, r: pasteroll_render::Rect) {
        let at = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        self.mouse(MouseKind::Move, at);
        self.mouse(MouseKind::Down, at);
        self.mouse(MouseKind::Up, at);
    }
}

fn two_chosen_with_card() -> (H, u64) {
    let mut h = four();
    let g = h.open();
    h.click_row(1, CTRL); // c
    h.click_row(3, CTRL); // a
    h.click_window(g, CTRL);
    (h, g)
}

#[test]
fn ctrl_clicking_where_to_paste_opens_the_options_instead_of_pasting() {
    let (mut h, _) = two_chosen_with_card();
    let card = h.card().expect("the card is open");
    assert!(h.p.pastes.is_empty() && h.pasted_texts().is_empty(), "nothing was pasted yet");
    assert_eq!(card.title, "Paste 2 clips together");
    assert_eq!(card.preview, "c\na");
    assert_eq!(card.groups.len(), 3);
    assert_eq!(card.groups[0].selected, 0, "new line to start with");
}

#[test]
fn enter_on_the_card_pastes_with_what_was_chosen_there() {
    let (mut h, g) = two_chosen_with_card();
    h.key_ev(g, Key::Down); // Space
    h.key_ev(g, Key::Down); // Comma
    assert_eq!(h.card().unwrap().preview, "c, a");
    h.enter(g);
    assert_eq!(h.pasted_texts(), vec!["c, a"]);
    assert!(!h.c.is_open(), "the paste ends the session");
}

#[test]
fn a_list_style_and_an_order_change_the_result() {
    let (mut h, g) = two_chosen_with_card();
    h.key_ev(g, Key::Tab); // List style
    h.key_ev(g, Key::Down); // Numbered
    h.key_ev(g, Key::Tab); // Order
    h.key_ev(g, Key::Down); // Newest first
    assert_eq!(h.card().unwrap().preview, "1. c\n2. a");
    h.key_ev(g, Key::Down); // Oldest first
    assert_eq!(h.card().unwrap().preview, "1. a\n2. c");
    h.enter(g);
    assert_eq!(h.pasted_texts(), vec!["1. a\n2. c"]);
}

#[test]
fn the_buttons_and_chips_work_with_the_mouse() {
    let (mut h, _) = two_chosen_with_card();
    let g = h.card_geometry();
    h.click_at(g.chips[0][3]); // Tab
    assert_eq!(h.card().unwrap().groups[0].selected, 3);
    assert_eq!(h.card().unwrap().preview, "c    a", "a tab shows as spaces in the preview");
    h.click_at(g.chips[1][2]); // Bulleted
    assert_eq!(h.card().unwrap().groups[1].selected, 2);
    h.click_at(g.paste);
    assert_eq!(h.pasted_texts(), vec!["- c\t- a"]);
}

#[test]
fn copy_on_the_card_copies_the_joined_text_and_pastes_nothing() {
    let (mut h, g) = two_chosen_with_card();
    h.key_ev(g, Key::Down); // Space
    h.key_ev(g, Key::CtrlC);
    assert_eq!(h.pasted_texts(), vec!["c a"]);
    assert!(h.p.pastes.is_empty(), "nothing is pasted");
    assert!(!h.c.is_open());
}

#[test]
fn esc_goes_back_to_the_carousel_with_the_clips_still_chosen() {
    let (mut h, g) = two_chosen_with_card();
    h.key_ev(g, Key::Escape);
    assert!(h.card().is_none() && h.c.is_open());
    assert_eq!(h.chosen().len(), 2);
    h.key_ev(g, Key::Escape);
    assert!(h.chosen().is_empty(), "the next Esc forgets the choice");
}

#[test]
fn the_card_is_modal() {
    let (mut h, g) = two_chosen_with_card();
    // a click on the carousel behind it does nothing, and nor does an outside click
    let before = h.chosen();
    let at = (30.0, 400.0);
    h.mouse(MouseKind::Down, at);
    h.mouse(MouseKind::Up, at);
    h.click_window(g, Modifiers::default());
    assert!(h.card().is_some(), "still open");
    assert_eq!(h.chosen(), before);
    assert!(h.pasted_texts().is_empty(), "an outside click does not paste while the card is up");
    // typing does not reach the search box
    h.key_ev(g, Key::Char('z'));
    assert_eq!(h.c.query(), Some(""));
}

#[test]
fn the_card_remembers_its_choices_for_next_time() {
    let (mut h, g) = two_chosen_with_card();
    h.key_ev(g, Key::Down);
    h.key_ev(g, Key::Down); // Comma
    h.enter(g);
    // the first multi-paste is now the top row, so c and a are one row further down
    let g = h.open();
    h.click_row(2, CTRL);
    h.click_row(4, CTRL);
    h.click_window(g, CTRL);
    assert_eq!(h.card().unwrap().groups[0].selected, 2, "comma again");
    // a plain paste is still one per line
    h.key_ev(g, Key::Escape);
    assert_eq!(h.pasted_after_click(g).last().map(String::as_str), Some("c\na"));
}

#[test]
fn ctrl_e_with_multi_paste_on_opens_the_options() {
    let mut h = four();
    let g = h.open();
    h.key_ev(g, Key::CtrlM);
    h.click_row(1, Modifiers::default());
    h.click_row(2, Modifiers::default());
    h.key_ev(g, Key::CtrlE);
    assert!(h.card().is_some() && !h.c.viewer_is_open());
    h.enter(g);
    assert_eq!(h.pasted_texts(), vec!["c\nb"]);
}

#[test]
fn ctrl_e_with_multi_paste_on_and_too_few_chosen_says_so() {
    let mut h = four();
    let g = h.open();
    h.key_ev(g, Key::CtrlM);
    h.click_row(1, Modifiers::default());
    h.key_ev(g, Key::CtrlE);
    assert!(h.card().is_none() && !h.c.viewer_is_open());
    assert!(h.footer().contains("Choose two or more"), "{}", h.footer());
}

#[test]
fn ctrl_e_without_multi_paste_is_still_the_expanded_viewer() {
    let mut h = four();
    let g = h.open();
    h.key_ev(g, Key::CtrlE);
    assert!(h.c.viewer_is_open());
}

#[test]
fn a_terminal_asks_on_the_card_before_a_multi_line_paste() {
    let mut h = four();
    h.p.foreground = Some(target(1, "windowsterminal.exe"));
    let g = h.open();
    h.click_row(0, CTRL);
    h.click_row(1, CTRL);
    h.click_window(g, CTRL);
    h.enter(g);
    assert!(h.p.pastes.is_empty(), "a second Enter is needed");
    assert!(h.card().is_some_and(|c| c.note.contains("terminal")), "the question is on the card");
    h.enter(g);
    assert_eq!(h.pasted_texts(), vec!["d\nc"]);
}

// ---------------------------------------------------------------- the card collapsing into a row

impl H {
    /// Runs the timer until the card has stopped moving.
    fn settle_card(&mut self) {
        for _ in 0..60 {
            self.p.now_ms += 16;
            self.send(Event::Tick);
            if !self.p.animating {
                return;
            }
        }
        panic!("the card kept moving");
    }

    /// The height of the active row, in DIP.
    fn active_height(&mut self) -> f32 {
        let vm = self.vm();
        let size = self.p.window();
        let g = pasteroll_render::geometry(&vm, (size.0 as f32, size.1 as f32), 1.0);
        g.rows[vm.active].expect("the active row is on show").h
    }
}

#[test]
fn multi_paste_collapses_the_tall_card_into_a_row_and_back() {
    let mut h = four();
    let g = h.open();
    assert_eq!(h.vm().collapse, 0.0);
    let tall = h.active_height();
    assert!(tall > 100.0, "{tall}");
    h.key_ev(g, Key::CtrlM);
    assert!(h.p.animating, "the timer speeds up while the card moves");
    h.settle_card();
    assert_eq!(h.vm().collapse, 1.0);
    assert_eq!(h.active_height(), 28.0, "a row like the others");
    h.key_ev(g, Key::CtrlM);
    h.settle_card();
    assert_eq!(h.vm().collapse, 0.0);
    assert_eq!(h.active_height(), tall, "and the card opens again");
}

#[test]
fn the_card_is_part_way_while_it_moves() {
    let mut h = four();
    let g = h.open();
    let tall = h.active_height();
    h.key_ev(g, Key::CtrlM);
    let mut last = tall;
    for _ in 0..4 {
        h.p.now_ms += 40;
        h.send(Event::Tick);
        let now = h.active_height();
        assert!(now <= last, "it only shrinks: {now} after {last}");
        last = now;
    }
    let c = h.vm().collapse;
    assert!(c > 0.0 && c < 1.0, "{c}");
    assert!(last < tall && last > 28.0, "{last}");
}

#[test]
fn choosing_clips_any_way_collapses_the_card_and_clearing_opens_it() {
    let mut h = four();
    let g = h.open();
    h.click_row(2, CTRL);
    h.settle_card();
    assert_eq!(h.vm().collapse, 1.0, "a Ctrl+click is enough, without the button");
    assert_eq!(h.chosen().len(), 1);
    h.key_ev(g, Key::Escape);
    h.settle_card();
    assert!(h.chosen().is_empty());
    assert_eq!(h.vm().collapse, 0.0, "nothing chosen: the card is back");
}

#[test]
fn the_card_stays_while_multi_paste_is_on_with_nothing_chosen_and_in_no_bloat_it_never_moves() {
    let mut h = four();
    let g = h.open();
    h.key_ev(g, Key::CtrlM);
    h.settle_card();
    assert!(h.chosen().is_empty());
    assert_eq!(h.vm().collapse, 1.0, "the button being on is enough");

    let mut b = four();
    b.c.init_ui_mode(UiMode::NoBloat);
    b.p.mode = UiMode::NoBloat;
    let g = b.open();
    b.key_ev(g, Key::CtrlM);
    b.p.now_ms += 400;
    b.send(Event::Tick);
    assert_eq!(b.vm().collapse, 0.0);
    assert!(!b.p.animating);
}

#[test]
fn closing_the_carousel_mid_move_lets_the_timer_slow_down_again() {
    let mut h = four();
    let g = h.open();
    h.key_ev(g, Key::CtrlM);
    assert!(h.p.animating);
    h.key_ev(g, Key::Escape); // the first Escape turns nothing off, the second closes
    h.key_ev(g, Key::Escape);
    if h.c.is_open() {
        h.key_ev(g, Key::Escape);
    }
    assert!(!h.c.is_open());
    assert!(!h.p.animating);
}

#[test]
fn more_rows_are_loaded_once_the_list_is_all_rows() {
    let names: Vec<String> = (0..30).map(|i| format!("clip {i}")).collect();
    let clips: Vec<Clip<'_>> = names.iter().map(|n| Clip::Text(n.as_str())).collect();
    let mut h = H::new(&clips);
    let g = h.open();
    let tall = h.vm().rows.len();
    h.key_ev(g, Key::CtrlM);
    h.settle_card();
    let vm = h.vm();
    assert!(vm.rows.len() > tall, "{} rows, was {tall}", vm.rows.len());
    let size = h.p.window();
    let geo = pasteroll_render::geometry(&vm, (size.0 as f32, size.1 as f32), 1.0);
    assert!(geo.rows.iter().filter(|r| r.is_some()).count() >= 11, "the list is full of rows");
    h.key_ev(g, Key::CtrlM);
    h.settle_card();
    assert_eq!(h.vm().rows.len(), tall);
}

// ---------------------------------------------------------------- small pictures in the rows

#[test]
fn picture_rows_get_a_small_picture_and_the_tall_card_does_not() {
    use pasteroll_render::RowKind;
    // newest first: d, picture B, c, picture A, a
    let mut h = H::new(&[Clip::Text("a"), Clip::Gradient(60, 40), Clip::Text("c"), Clip::Gradient(40, 60), Clip::Text("d")]);
    h.open();
    let pictures = [1usize, 3];
    let mut got = false;
    for _ in 0..300 {
        h.send(Event::Wake);
        let vm = h.vm();
        if pictures.iter().all(|&i| vm.rows[i].thumb.is_some()) {
            got = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(got, "the small pictures never arrived");
    let vm = h.vm();
    for (i, row) in vm.rows.iter().enumerate() {
        match row.kind {
            RowKind::Image => {
                let t = row.thumb.as_ref().unwrap();
                assert!(t.width <= 80 && t.height <= 44, "{} x {}", t.width, t.height);
                assert!(row.ratio > 0.0);
            }
            _ => assert!(row.thumb.is_none(), "row {i} is not a picture"),
        }
    }
}

#[test]
fn the_card_that_collapses_over_a_picture_gets_one_too() {
    let mut h = H::new(&[Clip::Text("a"), Clip::Gradient(60, 40)]);
    let g = h.open();
    assert!(h.vm().rows[0].thumb.is_none(), "the tall card shows the picture itself");
    h.key_ev(g, Key::CtrlM);
    h.settle_card();
    let mut got = false;
    for _ in 0..300 {
        h.send(Event::Wake);
        if h.vm().rows[0].thumb.is_some() {
            got = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(got, "the collapsed card never got its picture");
}

#[test]
fn no_bloat_rows_carry_no_small_pictures() {
    let mut h = H::new(&[Clip::Text("a"), Clip::Gradient(60, 40), Clip::Text("c")]);
    h.c.init_ui_mode(UiMode::NoBloat);
    h.p.mode = UiMode::NoBloat;
    h.open();
    assert!(h.vm().rows.iter().all(|r| r.thumb.is_none()));
}


#[test]
fn batch_copy_and_cancel_do_not_send_paste_keys() {
    for cancel in [true,false] {
        let mut h=H::new(&[Clip::Color(20),Clip::Color(40)]);
        h.p.desktop=Some(h.dir.clone());
        let g=h.open();
        h.send(Event::Key(Key::CtrlM,g));
        h.send(Event::Key(Key::CtrlA,g));
        h.send(Event::Key(Key::CtrlC,g));
        if cancel {h.send(Event::Key(Key::Escape,g));for _ in 0..10 {h.send(Event::Wake);}}
        else {h.wait_for(|h|!h.p.clipboard.is_empty());assert!(matches!(h.p.clipboard[0],Payload::Images{..}));}
        assert!(h.p.pastes.is_empty());
        if cancel {assert!(h.p.clipboard.is_empty());}
    }
}


#[test]
fn image_options_can_choose_inline_without_opening_the_editor() {
    let mut h=H::new(&[Clip::Color(10),Clip::Color(90)]);
    h.p.desktop=Some(h.dir.clone());
    let g=h.open();
    h.send(Event::Key(Key::CtrlM,g));
    h.send(Event::Key(Key::CtrlA,g));
    h.send(Event::Key(Key::CtrlE,g));
    assert!(h.vm().panel.is_some());
    h.send(Event::Key(Key::Down,g));
    h.send(Event::Key(Key::Enter,g));
    h.wait_for(|h|!h.p.clipboard.is_empty());
    assert!(matches!(h.p.clipboard[0],Payload::Images{inline:true,..}));
    assert_eq!(h.p.pastes.len(),1);
}
