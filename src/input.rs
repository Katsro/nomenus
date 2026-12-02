//! 触摸的焦点归属。
//!
//! 每根手指在**按下那一刻**决定归哪一层，之后移动与抬起都只喂给那一层，
//! 直到抬起。这样「按在按钮上又滑出去」不会漏给摇杆，「点在空白处」也不会
//! 误触上层。
//!
//! 层只有两层，顺序固定：UI 在上，世界在下。

use std::sync::Mutex;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layer {
    /// 页面与按钮：按下时命中控件才归它
    Ui,
    /// 摇杆与拾取：只有 HUD 页才接受
    World,
}

struct Claim {
    id: i32,
    layer: Layer,
}

static CLAIMS: Mutex<Vec<Claim>> = Mutex::new(Vec::new());

/// 这根手指归哪一层；没登记过就是 None。
pub fn layer_of(id: i32) -> Option<Layer> {
    let v = CLAIMS.lock().unwrap_or_else(|e| e.into_inner());
    v.iter().find(|c| c.id == id).map(|c| c.layer)
}

/// 登记归属。同一根手指重复登记以最后一次为准。
pub fn claim(id: i32, layer: Layer) {
    let mut v = CLAIMS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = v.iter_mut().find(|c| c.id == id) {
        c.layer = layer;
    } else {
        v.push(Claim { id, layer });
    }
}

/// 抬起时清掉。
pub fn release(id: i32) {
    let mut v = CLAIMS.lock().unwrap_or_else(|e| e.into_inner());
    v.retain(|c| c.id != id);
}

/// 手势取消 / 换页时全清。
pub fn clear() {
    CLAIMS.lock().unwrap_or_else(|e| e.into_inner()).clear();
}
