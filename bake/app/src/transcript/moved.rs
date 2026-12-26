// rune still delivers a press on a message when the touch became a sideways pan of a block
// inside it, so the message watches its touches, never taking them, to tell a tap from a drag.

use std::cell::Cell;

use rune::{ArenaDecision, ArenaEvent, ArenaMember, ArenaPointerKind, ContactTracker, El, RecognizerOutput};

const TAP_SLOP: f32 = 8.0;

thread_local! {
    static MOVED: Cell<bool> = const { Cell::new(false) };
}

#[derive(Default)]
struct Watch {
    from: Option<(f32, f32)>,
}

impl ArenaMember for Watch {
    fn name(&self) -> &'static str {
        "message-touch"
    }

    fn on_event(&mut self, event: &ArenaEvent, _: &ContactTracker, _: &mut Vec<RecognizerOutput>) -> ArenaDecision {
        let ArenaEvent::Pointer(p) = event else { return ArenaDecision::Pending };
        match p.kind {
            ArenaPointerKind::Down => {
                self.from = Some(p.pos);
                MOVED.set(false);
                ArenaDecision::Pending
            }
            ArenaPointerKind::Move => {
                if self.from.is_some_and(|(x, y)| (p.pos.0 - x).hypot(p.pos.1 - y) > TAP_SLOP) {
                    MOVED.set(true);
                }
                ArenaDecision::Pending
            }
            ArenaPointerKind::Up | ArenaPointerKind::Cancel => ArenaDecision::Reject,
        }
    }

    fn reset(&mut self) {
        self.from = None;
    }
}

pub fn watched(row: El) -> El {
    row.on_gesture_arena_any(
        |arena| {
            arena.add(Watch::default());
        },
        |_, _| {},
    )
}

pub fn moved() -> bool {
    MOVED.get()
}
