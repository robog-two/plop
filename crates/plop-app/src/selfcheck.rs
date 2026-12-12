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
        wait(500).await;
        let after = platform::frame(target);
        println!("--- hover on bubble 1: frame {:?} -> {:?}", (before.x, before.y, before.w, before.h), (after.x, after.y, after.w, after.h));
        let expanded = cx.update(|cx| hub.read(cx).bubbles[1].expanded);
        println!("bubble 1 expanded {expanded}");
        if !expanded {
            println!("FAIL hovering a bubble did not open it");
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
        println!("link drop: operation {op} accepted {accepted} received {:?}", platform::take_dropped_links());
        let (op, accepted) = platform::simulate_link_drop(main, "javascript:alert(1)", false);
        println!("script drop: operation {op} accepted {accepted} received {:?}", platform::take_dropped_links());
        println!("registered drag types {:?}", platform::registered_drag_types(main));

        frame_timing(hub.clone(), cx, &wait).await;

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
async fn frame_timing(hub: Entity<BubbleHub>, cx: &gpui::AsyncApp, wait: &impl Fn(u64) -> gpui::Task<()>) {
    use crate::bubbles::{epoch_ms, APPLY_LOG, FRAME_LOG};
    // Bubble 1 was dismissed above and bubble 2 is on the other side.
    let target = 2;
    for (label, open) in [("open", true), ("close", false)] {
        FRAME_LOG.lock().unwrap().clear();
        APPLY_LOG.lock().unwrap().clear();
        let start = epoch_ms();
        cx.update(|cx| hub.update(cx, |h, cx| h.set_hover(target, open, cx)));
        wait(if open { 700 } else { 900 }).await;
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
}

fn rss_kb() -> String {
    let pid = std::process::id().to_string();
    std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &pid])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}
