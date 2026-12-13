//! Development aid. With PLOP_SELFCHECK set, the app moves, resizes and scrolls
//! its own windows, and prints what AppKit reports about them, then quits.
//! It reads nothing from the screen.

use std::time::Duration;

use gpui::{App, Entity, EntityInputHandler, WindowHandle};
use plop_app::bubble_layout::Rect;

use crate::bubbles::BubbleHub;
use crate::platform;
use crate::Root;

pub fn run(handle: WindowHandle<Root>, hub: Entity<BubbleHub>, cx: &mut App) {
    cx.spawn(async move |cx| {
        let wait = |ms: u64| cx.background_executor().timer(Duration::from_millis(ms));
        wait(2500).await;
        let mut failures = 0usize;
        let main = cx.update(|cx| handle.update(cx, |_, w, _| platform::ns_window(w)).ok().flatten()).unwrap();
        let bubble_windows = |cx: &mut App| hub.read(cx).bubbles.iter().map(|b| b.window()).collect::<Vec<_>>();

        let report = |label: &str, cx: &mut App| {
            println!("--- {label}");
            let f = platform::facts(main);
            println!("main  frame {:?} level {} key {} children {} app_active {}", f.frame, f.level, f.is_key, f.child_count, platform::is_active_app());
            for (i, w) in bubble_windows(cx).into_iter().enumerate() {
                match w {
                    Some(w) => {
                        let f = platform::facts(w);
                        println!(
                            "bubble {i} frame ({:.0},{:.0} {:.0}x{:.0}) level {} parent {} key {} can_become_key {} alpha {} ignores_mouse {} behavior {}",
                            f.frame.x, f.frame.y, f.frame.w, f.frame.h, f.level, f.has_parent, f.is_key, f.can_become_key, f.alpha, f.ignores_mouse, f.collection_behavior
                        );
                        println!(
                            "bubble {i} style_mask {} borderless {} content {:?} gpui_view {:?} fills {}",
                            f.style_mask, platform::is_borderless(f.style_mask), f.content, f.gpui_view,
                            f.content == (f.frame.w, f.frame.h) && f.gpui_view == f.content
                        );
                        let wanted = hub.read(cx).bubbles[i].frame;
                        let near = (f.frame.x - wanted.x).abs() <= 1.0 && (f.frame.y - wanted.y).abs() <= 1.0 && f.frame.w == wanted.w && f.frame.h == wanted.h;
                        println!("bubble {i} frame_matches_request {near} (asked {:?})", wanted);
                    }
                    None => println!("bubble {i} not open"),
                }
            }
        };

        cx.update(|cx| report("start", cx));
        println!("rss_kb {}", rss_kb());

        // The document: typing, deleting and Reveal Codes on the raw text.
        cx.update(|cx| {
            handle
                .update(cx, |root, window, cx| {
                    root.editor.update(cx, |e, cx| {
                        println!("--- document");
                        println!("start: raw {:?} visible {:?}", &e.raw()[..24], &e.visible_text()[..16]);
                        e.replace_text_in_range(Some(0..0), "<", window, cx);
                        println!("typed <: raw {:?} visible {:?}", &e.raw()[..30], &e.visible_text()[..16]);
                        e.replace_text_in_range(Some(0..1), "", window, cx);
                        println!("deleted it: raw {:?} caret {:?}", &e.raw()[..24], e.selection());
                        e.replace_text_in_range(Some(0..0), "\u{e9}", window, cx);
                        println!("typed e acute: raw {:?}", &e.raw()[..28]);
                        e.replace_text_in_range(Some(0..1), "", window, cx);
                        e.toggle_reveal(window, cx);
                        println!("reveal on {}: visible {:?}", e.is_revealed(), &e.visible_text()[..24]);
                        e.toggle_reveal(window, cx);
                        println!("reveal off {}: visible {:?}", e.is_revealed(), &e.visible_text()[..16]);
                        println!("paragraphs {}", e.paragraph_count());
                    })
                })
                .ok()
        });
        if let Ok(path) = std::env::var("PLOP_DOCUMENT") {
            println!("--- package {path}: file package {}", platform::is_file_package(&path));
        }

        // Focus: ask AppKit to make a bubble key, as a click would.
        let first = cx.update(|cx| hub.read(cx).bubbles[0].window().unwrap());
        platform::try_make_key(first);
        wait(200).await;
        println!("--- after asking a bubble to become key");
        println!("main key {} bubble key {}", platform::is_key_window(main), platform::is_key_window(first));

        // Hover and click, sent through the window's normal mouse path.
        let target = cx.update(|cx| hub.read(cx).bubbles[1].window().unwrap());
        // The typing above hides the bubbles for a moment, and a hidden bubble
        // ignores the pointer, so let them come back first.
        wait(1500).await;
        let before = platform::frame(target);
        println!("bubble 1 accepts pointer before hover: {}", cx.update(|cx| hub.read(cx).motion.accepts_pointer(1)));
        let inside = 20.0 + plop_app::popover::margin() as f64;
        platform::post_mouse(target, 5, inside, inside);
        wait(80).await;
        // Read now: the pointer was put at the droplet's old spot, which the
        // opened card may not cover, so the card may close again later.
        let opened = cx.update(|cx| hub.read(cx).bubbles[1].expanded);
        failures += cx.update(|cx| check_viewports("bubble 1 just opened", handle, &hub, cx));
        wait(420).await;
        failures += cx.update(|cx| check_viewports("bubble 1 open", handle, &hub, cx));
        let after = platform::frame(target);
        println!("--- hover on bubble 1: frame {:?} -> {:?}", (before.x, before.y, before.w, before.h), (after.x, after.y, after.w, after.h));
        println!("bubble 1 expanded {opened}");
        if !opened {
            println!("FAIL hovering a bubble did not open it");
            failures += 1;
        }
        // Only one bubble is open, and the open card is in front of every other bubble.
        {
            let front_of_all = |cx: &mut App, i: usize| {
                let order = platform::window_order();
                let at = |k: usize| platform::window_number(hub.read(cx).bubbles[k].window().unwrap());
                let mine = order.iter().position(|&w| w == at(i));
                (0..hub.read(cx).bubbles.len()).filter(|&k| k != i).all(|k| order.iter().position(|&w| w == at(k)) > mine)
            };
            let open_count = |cx: &mut App| hub.read(cx).bubbles.iter().filter(|b| b.expanded).count();
            cx.update(|cx| hub.update(cx, |h, cx| h.set_hover(2, true, cx)));
            wait(60).await;
            let (c, f2) = cx.update(|cx| (open_count(cx), front_of_all(cx, 2)));
            println!("--- one open: bubble 2 opened, open count {c}, in front of all {f2}");
            // Bubble 1 is lower in the order than bubble 2 by the order they were attached.
            cx.update(|cx| hub.update(cx, |h, cx| h.set_hover(1, true, cx)));
            wait(60).await;
            let (c, f1, e2) = cx.update(|cx| (open_count(cx), front_of_all(cx, 1), hub.read(cx).bubbles[2].expanded));
            println!("--- one open: bubble 1 took over, open count {c}, bubble 2 still open {e2}, bubble 1 in front of all {f1}");
            if c != 1 || e2 || !f1 {
                println!("FAIL the second bubble should replace the first and be in front");
                failures += 1;
            }
            let main_open = cx.update(|cx| handle.update(cx, |_, w, _| platform::ns_window(w)).ok().flatten()).unwrap();
            platform::bring_forward(main_open);
            wait(100).await;
            let (f1, key) = cx.update(|cx| (front_of_all(cx, 1), platform::is_key_window(main_open)));
            println!("--- document window brought forward: bubble 1 still in front of all {f1}, document key {key}");
            if !f1 || !key {
                println!("FAIL order or focus did not survive the document window coming forward");
                failures += 1;
            }
            cx.update(|cx| hub.update(cx, |h, cx| h.set_hover(1, false, cx)));
            wait(60).await;
            let f1 = cx.update(|cx| front_of_all(cx, 1));
            println!("--- while bubble 1 closes it stays in front {f1}");
            wait(600).await;
            cx.update(|cx| hub.update(cx, |h, cx| h.set_hover(1, true, cx)));
            wait(60).await;
        }
        // Clicks cannot be sent from inside the process (AppKit input handling
        // ignores them), so the Copy and Dismiss actions are called directly.
        cx.update(|cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("x".to_string())));
        cx.update(|cx| hub.update(cx, |h, cx| h.copy(1, cx)));
        let clipboard = cx.update(|cx| cx.read_from_clipboard().and_then(|c| c.text()));
        let expected = cx.update(|cx| hub.read(cx).bubbles[1].passage.text.clone());
        println!("--- Copy action: clipboard matches passage {}", clipboard.as_deref() == Some(expected.as_str()));
        cx.update(|cx| hub.update(cx, |h, cx| h.dismiss(1, cx)));
        wait(200).await;
        let gone = platform::facts(target);
        println!("--- Dismiss action: dismissed {} alpha {} frame {:?}", cx.update(|cx| hub.read(cx).bubbles[1].dismissed), gone.alpha, (gone.frame.w, gone.frame.h));

        // Move the window.
        let mut f = platform::frame(main);
        f.x += 150.0;
        f.y += 40.0;
        platform::set_frame(main, &f);
        wait(500).await;
        cx.update(|cx| report("after move by 150,40", cx));

        // Resize the window.
        let mut f = platform::frame(main);
        f.w -= 120.0;
        f.h -= 80.0;
        platform::set_frame(main, &f);
        wait(500).await;
        cx.update(|cx| report("after resize by -120,-80", cx));
        failures += cx.update(|cx| check_viewports("after resize", handle, &hub, cx));

        // Drag the handle, as a person would, and read back the wrap.
        let wrap = |cx: &mut App| handle.update(cx, |root, _, cx| root.editor.read(cx).wrap_report()).ok().flatten();
        let before = cx.update(|cx| wrap(cx));
        // Inside an update, as a real drag is, so the app is borrowed.
        let asked = cx.update(|_| crate::decor_window::check_drag(-260.0, 0.0));
        println!("--- handle drag asked {asked:?}");
        wait(400).await;
        let after = cx.update(|cx| wrap(cx));
        println!("wrap before {before:?} after {after:?}");
        failures += cx.update(|cx| check_viewports("after handle drag", handle, &hub, cx));
        match (before, after) {
            (Some(b), Some(a)) if a.0 < b.0 - 1.0 && a.1 != b.1 => println!("ok   wrap width {:.0} -> {:.0}, lines {} -> {}", b.0, a.0, b.1, a.1),
            _ => {
                println!("FAIL the editor did not rewrap after the handle drag");
                failures += 1;
            }
        }
        cx.update(|_| crate::decor_window::check_drag(260.0, 0.0));
        wait(400).await;
        failures += cx.update(|cx| check_viewports("after dragging back", handle, &hub, cx));

        // Scroll the document.
        cx.update(|cx| handle.update(cx, |root, _, cx| root.editor.update(cx, |e, cx| e.set_scroll_y(260.0, cx))).ok());
        wait(500).await;
        cx.update(|cx| report("after scrolling 260", cx));
        cx.update(|cx| handle.update(cx, |root, _, cx| root.editor.update(cx, |e, cx| e.set_scroll_y(0.0, cx))).ok());
        wait(400).await;

        // Typing: hide at once, return after one second.
        cx.update(|cx| hub.update(cx, |h, cx| h.key_pressed(cx)));
        wait(100).await;
        cx.update(|cx| report("100 ms after a key", cx));
        wait(1200).await;
        cx.update(|cx| report("1300 ms after a key", cx));

        // No room outside: fill the screen area.
        let area: Rect = platform::screen_area(main);
        platform::set_frame(main, &area);
        wait(600).await;
        cx.update(|cx| report("window fills the screen area", cx));

        // Link drop path.
        let (op, accepted) = platform::simulate_link_drop(main, "https://example.com/page", false);
        println!("link drop: operation {op} accepted {accepted} received {:?}", platform::take_dropped_links(main));
        let (op, accepted) = platform::simulate_link_drop(main, "javascript:alert(1)", false);
        println!("script drop: operation {op} accepted {accepted} received {:?}", platform::take_dropped_links(main));
        println!("registered drag types {:?}", platform::registered_drag_types(main));

        failures += frame_timing(handle, hub.clone(), cx, &wait).await;

        let count = crate::bubbles::RENDER_COUNT.load(std::sync::atomic::Ordering::Relaxed);
        let nanos = crate::bubbles::RENDER_NANOS.load(std::sync::atomic::Ordering::Relaxed);
        let rasters = crate::bubbles::RASTER_COUNT.load(std::sync::atomic::Ordering::Relaxed);
        let raster_nanos = crate::bubbles::RASTER_NANOS.load(std::sync::atomic::Ordering::Relaxed);
        println!(
            "--- cost: rss_kb {} bubble view builds {count} average {} microseconds; droplet pictures built {rasters} average {} microseconds",
            rss_kb(),
            nanos / count.max(1) / 1000,
            raster_nanos / rasters.max(1) / 1000
        );
        let cards = crate::bubbles::CARD_COUNT.load(std::sync::atomic::Ordering::Relaxed);
        let card_nanos = crate::bubbles::CARD_NANOS.load(std::sync::atomic::Ordering::Relaxed);
        println!("--- popover pictures built {cards} average {} microseconds", card_nanos / cards.max(1) / 1000);
        // Closing the document closes its bubble windows. This crashed once
        // when the bubble windows had their class switched, so it stays checked.
        let before = cx.update(|cx| cx.windows().len());
        cx.update(|cx| {
            handle.update(cx, |_, w, _| w.remove_window()).ok();
        });
        wait(800).await;
        let after = cx.update(|cx| cx.windows().len());
        println!("--- close: windows {before} -> {after}");
        if failures > 0 {
            println!("FAIL {failures} viewport or wrap checks failed");
            std::process::exit(1);
        }
        if after != 0 {
            println!("FAIL closing the document left {after} windows open");
            std::process::exit(1);
        }
        println!("ok   closing the document closes every window without crashing");
        cx.update(|cx| cx.quit());
    })
    .detach();
}

/// Opens and closes a bubble by hover and reports how smooth the change was,
/// from the times bubble views were built.
async fn frame_timing(
    handle: WindowHandle<Root>,
    hub: Entity<BubbleHub>,
    cx: &gpui::AsyncApp,
    wait: &impl Fn(u64) -> gpui::Task<()>,
) -> usize {
    let mut failures = 0;
    use crate::bubbles::{epoch_ms, APPLY_LOG, FRAME_LOG};
    // Bubble 1 was dismissed above and bubble 2 is on the other side.
    let target = 2;
    for (label, open) in [("open", true), ("close", false)] {
        FRAME_LOG.lock().unwrap().clear();
        APPLY_LOG.lock().unwrap().clear();
        let start = epoch_ms();
        cx.update(|cx| hub.update(cx, |h, cx| h.set_hover(target, open, cx)));
        wait(60).await;
        failures += cx.update(|cx| check_viewports(&format!("bubble {target} {label} started"), handle, &hub, cx));
        wait(if open { 640 } else { 840 }).await;
        failures += cx.update(|cx| check_viewports(&format!("bubble {target} {label} finished"), handle, &hub, cx));
        let frames: Vec<(usize, f64, u64)> = FRAME_LOG.lock().unwrap().clone();
        let applies: Vec<(f64, u64)> = APPLY_LOG.lock().unwrap().clone();
        let mine: Vec<&(usize, f64, u64)> = frames.iter().filter(|f| f.0 == target).collect();
        let others = frames.len() - mine.len();
        let mut gaps: Vec<f64> = mine.windows(2).map(|w| w[1].1 - w[0].1).collect();
        gaps.sort_by(|a, b| a.partial_cmp(b).unwrap());
        // Only the frames during the change itself, which is about 230 ms.
        let during: Vec<f64> = mine.iter().filter(|f| f.1 - start < 260.0).map(|f| f.1).collect();
        let n = during.len();
        let mean_gap = if gaps.is_empty() { 0.0 } else { gaps.iter().sum::<f64>() / gaps.len() as f64 };
        let p95 = gaps.get(gaps.len().saturating_sub(1) * 95 / 100).copied().unwrap_or(0.0);
        let max_gap = gaps.last().copied().unwrap_or(0.0);
        let mut builds: Vec<f64> = mine.iter().map(|f| f.2 as f64 / 1000.0).collect();
        builds.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let mean_build = builds.get(builds.len() / 2).copied().unwrap_or(0.0);
        let mean_apply = applies.iter().map(|a| a.1 as f64).sum::<f64>() / applies.len().max(1) as f64 / 1000.0;
        println!("frame times {label}: {:?}", mine.iter().map(|f| ((f.1 - start) * 10.0).round() / 10.0).collect::<Vec<_>>());
        println!(
            "--- frames, {label}: {n} in the first 260 ms ({:.0} per second), gap mean {mean_gap:.1} ms, p95 {p95:.1} ms, max {max_gap:.1} ms; view build median {mean_build:.0} us; apply {mean_apply:.0} us x {}; other bubbles redrawn {others}",
            n as f64 / 0.26,
            applies.len()
        );
    }
    failures
}

/// Prints each window's GPUI viewport beside AppKit's content size and frame,
/// and returns how many do not agree. Earlier checks compared AppKit only.
fn check_viewports(label: &str, handle: WindowHandle<Root>, hub: &Entity<BubbleHub>, cx: &mut App) -> usize {
    let mut rows: Vec<(String, Option<(f32, f32)>, Option<platform::NsWindow>)> = Vec::new();
    let main = handle.update(cx, |_, w, _| (w.viewport_size(), platform::ns_window(w))).ok();
    rows.push(("main".into(), main.map(|m| (f32::from(m.0.width), f32::from(m.0.height))), main.and_then(|m| m.1)));
    let bubbles: Vec<_> = hub.read(cx).bubbles.iter().map(|b| b.handle).collect();
    for (i, h) in bubbles.into_iter().enumerate() {
        let Some(h) = h else { continue };
        let got = h.update(cx, |_, w, _| (w.viewport_size(), platform::ns_window(w))).ok();
        rows.push((format!("bubble {i}"), got.map(|m| (f32::from(m.0.width), f32::from(m.0.height))), got.and_then(|m| m.1)));
    }
    if let Some((ns, h)) = crate::decor_window::check_handle() {
        let size = h.update(cx, |_, w, _| (f32::from(w.viewport_size().width), f32::from(w.viewport_size().height))).ok();
        rows.push(("handle".into(), size, Some(ns)));
    }
    let mut bad = 0;
    for (name, viewport, ns) in rows {
        let (Some(viewport), Some(ns)) = (viewport, ns) else { continue };
        let f = platform::facts(ns);
        let ok = (viewport.0 - f.content.0).abs() < 0.5
            && (viewport.1 - f.content.1).abs() < 0.5
            && (f.content.0 - f.frame.w).abs() < 0.5
            && (f.content.1 - f.frame.h).abs() < 0.5;
        println!("viewport {label}: {name} gpui {:.0}x{:.0} content {:.0}x{:.0} frame {:.0}x{:.0} {}", viewport.0, viewport.1, f.content.0, f.content.1, f.frame.w, f.frame.h, if ok { "ok" } else { "FAIL" });
        if !ok {
            bad += 1;
        }
    }
    bad
}

fn rss_kb() -> String {
    let pid = std::process::id().to_string();
    std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &pid])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}
