package astl.nomenus.game;

import android.app.Activity;
import android.graphics.Color;
import android.graphics.Typeface;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.Button;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.TextView;

/**
 * 宿主壳的原生 UI：一层叠在 Surface 上面的页面栈。
 *
 * 三个页面：
 *   MAIN   标题 + 开始
 *   HUD    游戏画面，只留一个暂停钮
 *   PAUSE  暂停面板
 *
 * 页面自己不管渲染，只决定「触摸要不要往下传给游戏」。
 */
public final class Ui {

    public enum Page {
        MAIN,
        HUD,
        PAUSE
    }

    private final Activity act;
    private final FrameLayout root;
    private final View mainPage;
    private final View hudPage;
    private final View pausePage;

    private Page page = Page.MAIN;

    public Ui(Activity activity) {
        this.act = activity;
        this.root = new FrameLayout(activity);

        mainPage = buildMain();
        hudPage = buildHud();
        pausePage = buildPause();

        // 非 HUD 页面要把触摸吃掉，否则会穿透到 Surface 上的游戏
        mainPage.setOnTouchListener((v, e) -> true);
        pausePage.setOnTouchListener((v, e) -> true);

        root.addView(mainPage);
        root.addView(hudPage);
        root.addView(pausePage);

        apply();
    }

    public View root() {
        return root;
    }

    public Page page() {
        return page;
    }

    /** 只有 HUD 页面的触摸才进游戏。 */
    public boolean gameInput() {
        return page == Page.HUD;
    }

    public void show(Page p) {
        page = p;
        apply();
    }

    private void apply() {
        mainPage.setVisibility(page == Page.MAIN ? View.VISIBLE : View.GONE);
        hudPage.setVisibility(page == Page.HUD ? View.VISIBLE : View.GONE);
        pausePage.setVisibility(page == Page.PAUSE ? View.VISIBLE : View.GONE);
    }

    // ---------------------------------------------------------------- 页面

    private View buildMain() {
        LinearLayout box = column();
        box.setGravity(Gravity.CENTER);
        box.setBackgroundColor(0xF00B0C10);

        box.addView(title("NOMENUS", 64));
        box.addView(hint("voxel sandbox", 18));

        Button start = button("START");
        start.setOnClickListener(v -> show(Page.HUD));
        box.addView(start);

        return box;
    }

    private View buildHud() {
        FrameLayout layer = new FrameLayout(act);
        layer.setBackgroundColor(Color.TRANSPARENT);

        Button pause = button("II");
        FrameLayout.LayoutParams lp = new FrameLayout.LayoutParams(dp(56), dp(44));
        lp.gravity = Gravity.TOP | Gravity.END;
        lp.setMargins(0, dp(12), dp(12), 0);
        pause.setAlpha(0.45f);
        pause.setOnClickListener(v -> show(Page.PAUSE));
        layer.addView(pause, lp);

        return layer;
    }

    private View buildPause() {
        LinearLayout box = column();
        box.setGravity(Gravity.CENTER);
        box.setBackgroundColor(0xC80B0C10);

        box.addView(title("PAUSED", 40));

        Button resume = button("RESUME");
        resume.setOnClickListener(v -> show(Page.HUD));
        box.addView(resume);

        Button quit = button("MAIN MENU");
        quit.setOnClickListener(v -> show(Page.MAIN));
        box.addView(quit);

        return box;
    }

    // ---------------------------------------------------------------- 小工具

    private LinearLayout column() {
        LinearLayout box = new LinearLayout(act);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setLayoutParams(new ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        return box;
    }

    private TextView title(String text, int sp) {
        TextView tv = new TextView(act);
        tv.setText(text);
        tv.setTextColor(0xFFEFF1F6);
        tv.setTypeface(Typeface.MONOSPACE, Typeface.BOLD);
        tv.setTextSize(TypedValue.COMPLEX_UNIT_SP, sp);
        tv.setLetterSpacing(0.12f);
        tv.setGravity(Gravity.CENTER);
        tv.setPadding(0, dp(8), 0, dp(8));
        return tv;
    }

    private TextView hint(String text, int sp) {
        TextView tv = new TextView(act);
        tv.setText(text);
        tv.setTextColor(0xFF7A8398);
        tv.setTypeface(Typeface.MONOSPACE);
        tv.setTextSize(TypedValue.COMPLEX_UNIT_SP, sp);
        tv.setGravity(Gravity.CENTER);
        tv.setPadding(0, 0, 0, dp(24));
        return tv;
    }

    private Button button(String text) {
        Button b = new Button(act);
        b.setText(text);
        b.setAllCaps(false);
        b.setTypeface(Typeface.MONOSPACE, Typeface.BOLD);
        b.setTextSize(TypedValue.COMPLEX_UNIT_SP, 18);
        b.setTextColor(0xFFFFC840);
        b.setBackgroundColor(0x33FFFFFF);
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(dp(220), dp(52));
        lp.setMargins(0, dp(6), 0, dp(6));
        b.setLayoutParams(lp);
        return b;
    }

    private int dp(int v) {
        return Math.round(v * act.getResources().getDisplayMetrics().density);
    }
}
