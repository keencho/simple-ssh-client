//! 공용 움직임. 나타날 때 한 번(패널·대화상자·알림)과, 기다리는 동안 계속(돌기·깜빡임).
//! 같은 id 로 계속 그려지는 동안은 다시 돌지 않고, 사라졌다 다시 나타나면 처음부터 돈다.

// pulse·spinner 는 연결 중 표시(다음 단계)에서 씀
#![allow(dead_code)]

use std::time::Duration;

use gpui_kit::component::Sizable;
use gpui_kit::*;

/// 대화상자·알림
pub const FAST: Duration = Duration::from_millis(140);
/// 옆에서 들어오는 패널
pub const NORMAL: Duration = Duration::from_millis(200);

/// 투명 → 보임, (dx, dy) 만큼 밀려 있다가 제자리로. absolute 로 자리 잡은 요소에는 쓰지 말고 그 안쪽에 쓴다
pub fn enter<E: IntoElement + Styled + 'static>(el: E, id: impl Into<ElementId>, dur: Duration, dx: f32, dy: f32) -> AnimationElement<E> {
    el.with_animation(id, Animation::new(dur).with_easing(ease_out_quint()), move |e, t| {
        let k = 1.0 - t;
        e.opacity(t).relative().left(px(dx * k)).top(px(dy * k))
    })
}

/// 오른쪽에서 들어오기 (설정·도움말·파일 패널)
pub fn from_right<E: IntoElement + Styled + 'static>(el: E, id: impl Into<ElementId>) -> AnimationElement<E> {
    enter(el, id, NORMAL, 24.0, 0.0)
}

/// 위에서 살짝 내려오기 (명령 창)
pub fn drop_in<E: IntoElement + Styled + 'static>(el: E, id: impl Into<ElementId>) -> AnimationElement<E> {
    enter(el, id, FAST, 0.0, -8.0)
}

/// 아래에서 살짝 올라오기 (확인창·알림)
pub fn rise<E: IntoElement + Styled + 'static>(el: E, id: impl Into<ElementId>) -> AnimationElement<E> {
    enter(el, id, FAST, 0.0, 6.0)
}

/// 제자리에서 나타나기 (덮개)
/// 자리는 그대로라 absolute 덮개에도 쓸 수 있다
pub fn fade<E: IntoElement + Styled + 'static>(el: E, id: impl Into<ElementId>) -> AnimationElement<E> {
    el.with_animation(id, Animation::new(FAST).with_easing(ease_out_quint()), |e, t| e.opacity(t))
}

/// 기다리는 중: 천천히 깜빡임 (연결 중 점)
pub fn pulse<E: IntoElement + Styled + 'static>(el: E, id: impl Into<ElementId>) -> AnimationElement<E> {
    el.with_animation(id, Animation::new(Duration::from_millis(1200)).repeat().with_easing(pulsating_between(0.3, 1.0)), |e, t| e.opacity(t))
}

/// 기다리는 중: 도는 표시
pub fn spinner(color: Hsla) -> gpui_kit::component::spinner::Spinner {
    gpui_kit::component::spinner::Spinner::new().color(color).small()
}
