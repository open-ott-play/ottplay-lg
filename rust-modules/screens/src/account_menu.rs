//! The **profile menu** — a registered `Style::Sheet` surface on the shared `ModalStack`, opened
//! from the top-left profile chip. Switch Plex Home profile ("Change profile" → who's-watching),
//! "Sign out", "Sign in", Settings, and — in a lab build — "Send diagnostics".
//!
//! **Navigation owns its lifetime, its phase, its input scope and its dim.** It was
//! `ui/account_menu.rs` — a `Popover` plus three `static mut`s (`POP`, `TABLE`, `ROWS`) driven by
//! a `Route::Account { over: BarHost }` and a `key_account` ladder in the loop — until restructure
//! phase 10. What that route existed for is exactly what a surface gives for free: the page under
//! the panel stays on screen and stays the top PAGE, so there is nothing to name and nowhere to
//! "close back to". `BarHost` and the route variant are gone with it.
//!
//! Two things stay here that a reader may expect to find elsewhere, and both are deliberate:
//!
//! **The rows are a function of the account state, and that state is the persisted session** —
//! `Session::account`, read at mount and refreshed when the visible session changes. It used to be
//! `session::current().is_some()`, which is a *sentinel*, not a fact: the single-user (no Plex
//! Home) path leaves the active profile an empty `UserRef`, so every surface deciding on its
//! emptiness told a signed-in owner they were signed out. `peek`, not `load`: a menu opening must
//! never be able to WRITE the session file (`ci/check-deps.sh`'s `sessionwrite` gate).
//!
//! **[`chip_label`] lives here, beside the rows it has to agree with.** `ui/widgets.rs`'s
//! `profile_chip` labelled itself from `title.is_empty()`, so on a single-user account the two
//! surfaces disagreed on one screen: the menu headed itself with the owner's name while the chip
//! that opens it said "Sign in". Fixed 2026-08-23 by MOVING THE WORDS to one resolver rather than
//! writing the match a second time; two surfaces cannot drift on a question only one of them
//! answers. That is why `ui/widgets.rs` and `app/chrome.rs` both call INTO this module — the one
//! place in the tree where `ui/` names `screens/` in production code, and a debt that dies with
//! `profile_chip`'s standalone re-derivation when the frame plan lands (phase 11).

use std::borrow::Cow;

use std::convert::Infallible;

use ott_plex::plex::session::Account;
use crate::registry::{AppFx, AppLike, AuthLike, LoopReq};
use ott_ui::form::{Activation, Form, FormId, FormSection, FormTable, RowKey, RowKind};
use ott_ui::frame::Budget;
use ott_machine::machine::{
    Canon, Cx, Edge, Effects, EntryId, FocusKey, Fx, GroupId, Handled, InputKind, Key,
    LogicalState, Machine, NavOp,
};
use ott_ui::screen::{
    Activate, At, AxisMask, Dir, DrawFrame, EdgeRule, ElemKind, Focusable, GroupKind, GroupSpec,
    Hover, Placed, RenderStrategy, Screen, ScreenEvent, Scrim, Seat, Step, Stop,
};
use ott_ui::popover::Popover;
use ott_ui::table::{Row, Section, TableView};
use ott_ui::Rect;

/// What the highlighted row does on OK.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Ott,
    ChangeProfile,
    SignIn,
    SignOut,
    /// **Settings** — the reachable owner of Home sources, Privacy, Legal notices and About
    /// ([`crate::registry::AppArg::Settings`]). Offered in EVERY build and in **both**
    /// account states:
    /// someone who cannot sign in has still received a copy of this software, and LG's Privacy
    /// Guideline requires the policy to be readable *in the app* rather than only on the store
    /// listing.
    Settings,
    /// **Lab builds only** — snapshot the diagnostic ring and upload it (`crate::lab`). It is in
    /// this menu because it must be reachable with the D-PAD ALONE: the remote trigger is a colour
    /// button (BLUE, `wcode` 489 on the dev set), and an LG Cloud Test Lab virtual remote may not
    /// offer colour buttons at all — nor is that code guaranteed on a set nobody here has touched
    /// (`docs/lab-diagnostics.md` §7). Never offered in any other build —
    /// [`ott_platform::labcfg::menu_row_enabled`] is `false` at compile time.
    SendDiagnostics,
}

/// A row's identity IS its action. Its focus key is hand-assigned, never the enum's discriminant,
/// so reordering the form (or adding a variant) moves no key.
impl FormId for Action {
    fn key(&self) -> RowKey {
        RowKey(match self {
            Action::Ott => 6,
            Action::ChangeProfile => 1,
            Action::SignIn => 2,
            Action::SignOut => 3,
            Action::Settings => 4,
            Action::SendDiagnostics => 5,
        })
    }
}

impl Action {
    /// The focus element of this row (for a test, or a probe, that addresses it by identity).
    #[cfg(any(test, feature = "test-support"))]
    pub fn focus_key(self) -> u32 {
        self.key().0
    }
}

/// The pinned ~24px corner radius.
const PANEL_RAD: f32 = 24.0;
const PLEX_PANEL: Rect = Rect::new(32.0, 32.0, 388.0, 1016.0);

#[derive(Clone)]
enum PlexRow {
    Profile,
    MyLists,
    Search,
    Home,
    Library { title: String, target: ott_data::stores::browse::SectionAddress, current: bool },
}

impl PlexRow {
    fn key(&self, index: usize) -> u32 { 100 + index as u32 }
    fn label(&self) -> &str {
        match self {
            PlexRow::Profile => "",
            PlexRow::MyLists => ott_platform::i18n::msg::watchlist_page_title(),
            PlexRow::Search => ott_platform::i18n::msg::browse_chrome_search(),
            PlexRow::Home => ott_platform::i18n::msg::browse_chrome_home(),
            PlexRow::Library { title, .. } => title,
        }
    }
    fn icon(&self) -> ott_ui::icons::Icon {
        match self {
            PlexRow::Profile => ott_ui::icons::Icon::User,
            PlexRow::MyLists => ott_ui::icons::Icon::Bookmark,
            PlexRow::Search => ott_ui::icons::Icon::Search,
            PlexRow::Home => ott_ui::icons::Icon::Home,
            PlexRow::Library { .. } => ott_ui::icons::Icon::Library,
        }
    }
}

pub const SHAPE: &str =
    "AccountMenu{header:str,rows:[u32],sel:u32,table:TableViewMotion}";

/// What the menu's rows depend on — the account state, as plain values, so the builder reads no
/// global and a test can drive it with any combination.
struct AccountInputs {
    /// The account's own name (a managed profile or the roster owner), if it has one.
    name: Option<String>,
    signed_in: bool,
    /// *Change profile* is on offer: plex.tv can serve a roster and the Session has not refused this
    /// identity one (`switch_refused`, [`ott_session::auth::owner::SessionSnapshot::switch_refused`]).
    can_switch: bool,
    /// The lab-only *Send diagnostics* row ([`ott_platform::labcfg::menu_row_enabled`], compile-time `false`
    /// outside lab builds).
    lab: bool,
}

impl AccountInputs {
    /// Signed out, the only truthful action is signing in; offering "Change profile" there
    /// dead-ends in an empty who's-watching screen. Signed in, "Sign in" is a lie, so it is never
    /// offered — "Change profile" is, whenever plex.tv can serve a roster.
    ///
    /// `switch_refused` is the Session's published verdict that it CANNOT for the identity in use:
    /// plex.tv refused this identity a roster with nothing cached, or the session is a dev-token
    /// one. The row is hidden then, the same way a server-only session's is — it would open #132's
    /// read-out and nothing else. No verdict (never asked, plex.tv unreachable) keeps the row,
    /// because the row is what asks.
    fn of(acc: &Account, switch_refused: bool) -> Self {
        Self {
            name: acc.name.clone(),
            signed_in: acc.signed_in,
            can_switch: acc.can_switch && !switch_refused,
            lab: ott_platform::labcfg::menu_row_enabled(),
        }
    }
}

/// **What the profile CHIP calls the user** — the unfurled name beside the avatar, and the initial
/// inside it (its first character).
///
/// It lives here, not in `ui::widgets`, because it is a statement about the ACCOUNT and it has to
/// agree with the menu the chip opens. Every arm is one of this module's own answers:
///
/// - a name — the active managed profile, else the persisted roster's owner ([`Account::name`]);
/// - signed in and nameless — the localized Account label, the same word the menu heads itself with, which
///   is a missing NAME and not a missing user;
/// - signed out — the label of the one row the menu then offers, so the chip and the menu behind it
///   cannot say different things about the same press.
///
/// **The bug this replaced** was the chip deciding all three from `current().title.is_empty()`. An
/// account **without Plex Home** never gets a profile written at all, so that title is empty for a
/// signed-in owner and the chip offered them "Sign in" — which is the first thing a reviewer on a
/// fresh test account sees, and the last thing they should.
pub fn chip_label(acc: &Account) -> String {
    chip_text(acc.name.as_deref(), acc.signed_in)
}

/// [`chip_label`] from the two facts it is decided by, so the menu's own builder
/// ([`account_form`], which holds [`AccountInputs`] and no `Account`) asks the SAME rule.
fn chip_text(name: Option<&str>, signed_in: bool) -> String {
    match (name, signed_in) {
        (Some(n), _) => n.to_string(),
        (None, true) => ott_platform::i18n::msg::settings_account_title().to_string(),
        (None, false) => label(Action::SignIn).to_string(),
    }
}

fn label(a: Action) -> &'static str {
    match a {
        Action::Ott => "OTT TV",
        Action::ChangeProfile => ott_platform::i18n::msg::settings_account_change_profile(),
        Action::SignIn => ott_platform::i18n::msg::settings_account_sign_in(),
        Action::SignOut => ott_platform::i18n::msg::settings_account_sign_out(),
        Action::Settings => ott_platform::i18n::msg::settings_account_settings(),
        Action::SendDiagnostics => ott_platform::i18n::msg::settings_account_diagnostics(),
    }
}

/// The menu's header text and its one-section [`Form`], from [`AccountInputs`] — pure, so the
/// text-fit suite drives the real builder. A named account's own name is user text (the managed
/// profile or the roster owner), so it is a `server_header`; the fallback "Account" label is this
/// app's own word for a nameless signed-in account. A head that only repeats the chip's own label
/// ([`chip_label`]) is not drawn. **Reordering the menu is moving a line.**
fn account_form(inputs: &AccountInputs) -> (String, Form<Action, Action, Infallible>) {
    let header = inputs
        .name
        .clone()
        .unwrap_or_else(|| ott_platform::i18n::msg::settings_account_title().to_string());
    // The chip this menu hangs from already says who the account is (N-c): a head that only repeats
    // it is dropped (an empty header draws no header row), so the panel opens on its first action.
    // Signed out, the chip reads "Sign in" and the head "Account": different words, so it stays.
    let repeats_chip = header == chip_text(inputs.name.as_deref(), inputs.signed_in);
    let mut head = Section::new(if repeats_chip { String::new() } else { header.clone() });
    if inputs.name.is_some() && !repeats_chip {
        head = head.server_header();
    }
    let mut sec = FormSection::from_head(head);
    let signed_in = inputs.signed_in;
    // Where the user goes, then the one way out: Sign out is LAST, behind a rule, so it is never
    // one Down from where the menu opens and never beside the row a stray press would mean.
    let rows = [
        (Action::ChangeProfile, signed_in && inputs.can_switch),
        (Action::SignIn, !signed_in),
        (Action::Settings, true),
        (Action::Ott, true),
        (Action::SendDiagnostics, inputs.lab),
    ];
    for (action, offered) in rows {
        sec = sec.item_if(offered, action, RowKind::Button, action, action_row(action));
    }
    if signed_in {
        sec = sec.separator().item(Action::SignOut, RowKind::Button, Action::SignOut, action_row(Action::SignOut));
    }
    (header, Form::new().section(sec))
}

/// One action's row. Rows that leave for another screen carry the drill-in chevron ("Sign out"
/// acts in place); rows whose action ends something in place are destructive and so never where
/// the menu's focus starts ([`ott_ui::table::TableView::opening_row`]): with *Change profile*
/// hidden *Sign out* is the FIRST row, and a stray OK on a freshly opened menu must not sign
/// anyone out.
fn action_row(a: Action) -> Row {
    Row::new(label(a))
        .chevron(matches!(a, Action::ChangeProfile | Action::SignIn | Action::Settings | Action::Ott))
        .destructive(matches!(a, Action::SignOut))
}

/// Top-left popover, tucked under the profile chip.
///
/// `px` is the app's own side margin: it was a literal 80, which sat 16px outside the 5% overscan
/// frame — and the chip it hangs off is at `MARGIN_X`, so aligning the two is what the design meant
/// anyway. `py` clears `widgets::TOP_BAR_BOTTOM` (130) by a `space::MD`.
fn panel_rect(table: &TableView, measure: &dyn ott_machine::machine::Measure) -> Rect {
    let pw = table.menu_panel_width(measure);
    let px = ott_ui::consts::MARGIN_X;
    let py = 154.0f32;
    let ph = table.measured_height().clamp(120.0, 440.0);
    Rect::new(px, py, pw, ph)
}

/// The panel at its TALLEST, for the overscan audit ([`ott_ui::consts::SAFE`]) — the clamp
/// ceiling rather than a measured height, since the audit grades the widest state a surface can be
/// in and the height comes from a `TableView` no host test can measure.
#[cfg(any(test, feature = "test-support"))]
pub fn overscan_rects(out: &mut Vec<(&'static str, ott_ui::Rect)>) {
    let r = panel_rect(&TableView::new(), &ott_ui::fixture::FixtureMeasure);
    out.push((
        "account menu panel",
        ott_ui::Rect::new(r.x, r.y, ott_ui::table::MENU_MAX_W, 440.0),
    ));
}

pub struct AccountMenuScreen {
    entry: EntryId,
    header: String,
    form: FormTable<Action, Action, Infallible>,
    /// Rebuild on visible session landings as well as the initial mount. Focus keys name
    /// actions, not row positions, so a landing cannot turn an armed Settings press into Sign out.
    session_watch: ott_plex::plex::session::VisibleSessionWatch,
    /// The Session's published switch verdict the rows were built on
    /// ([`ott_session::auth::owner::SessionSnapshot::switch_refused`]) — a change rebuilds them.
    switch_refused: bool,
    locale_inputs: Option<AccountInputs>,
    built: bool,
    /// The open/close motion: the panel MORPHS out of the profile chip and back into it
    /// (`Popover::morphing` + `open_from`, the path every header menu takes: one opener rule,
    /// design review S11). It owns the glass's arrival; the chip itself is the host's opener lift
    /// ([`Screen::scrim`]'s `lifting`), so this draws no chip of its own.
    popover: Popover,
    plex_rows: Vec<PlexRow>,
    plex_selected: usize,
}

impl AccountMenuScreen {
    pub fn new(entry: EntryId) -> Self {
        Self {
            entry,
            header: ott_platform::i18n::msg::settings_account_title().to_string(),
            form: FormTable::new(crate::registry::BAND),
            built: false,
            session_watch: Default::default(),
            switch_refused: false,
            locale_inputs: None,
            popover: Popover::new().morphing(),
            plex_rows: Vec::new(),
            plex_selected: 0,
        }
    }

    /// Capture a settled session without blocking storage.
    fn build(&mut self, switch_refused: bool) {
        if self.built {
            return;
        }
        let Some(sess) = ott_plex::plex::session::peek_settled() else { return };
        self.built = true;
        let keep = self.form.selected_id().copied();
        let cur = ott_plex::plex::session::current();
        let acc = sess.account(cur.as_ref());
        self.switch_refused = switch_refused;
        let inputs = AccountInputs::of(&acc, switch_refused);
        let (header, form) = account_form(&inputs);
        self.locale_inputs = Some(inputs);
        self.header = header;
        // small one-word action list — BODY labels, not menu-size HEADLINE bold
        self.form.table.compact = true;
        // The action that was focused keeps its row when it survives the rebuild; otherwise (the
        // first build, or the row was taken away under an open menu) the menu OPENS afresh — on
        // its safe opening row, never on the neighbour that slid into the vacated place.
        self.form.set_or_open(form, keep.as_ref());
    }

    fn frame(&self, measure: &dyn ott_machine::machine::Measure) -> Rect {
        if ott_ui::theme::plex_ui() { return PLEX_PANEL; }
        panel_rect(&self.form.table, measure)
    }

    fn build_plex(&mut self, directory: Option<ott_data::stores::browse::DirectoryView<'_>>) {
        if !ott_ui::theme::plex_ui() || !self.plex_rows.is_empty() { return; }
        self.plex_rows = vec![PlexRow::Profile, PlexRow::MyLists, PlexRow::Search, PlexRow::Home];
        if let Some(directory) = directory {
            for section in directory.sections().iter().filter(|s| s.row.pinned) {
                if let Some(sid) = section.sid {
                    if let Some(target) = directory.section_address(sid, section.key) {
                        self.plex_rows.push(PlexRow::Library {
                            title: section.row.title.clone(), target, current: section.row.current,
                        });
                    }
                }
            }
        }
    }

    fn plex_row_frame(&self, index: usize) -> Option<Rect> {
        let row = self.plex_rows.get(index)?;
        let (y, h) = match row {
            PlexRow::Profile => (61.0, 64.0),
            PlexRow::MyLists => (180.0, 64.0),
            PlexRow::Search => (244.0, 64.0),
            PlexRow::Home => (308.0, 64.0),
            PlexRow::Library { .. } => (388.0 + (index.saturating_sub(4) as f32) * 64.0, 64.0),
        };
        Some(Rect::new(48.0, y, 356.0, h))
    }

    /// Commit the focused row. **Every action dismisses**, exactly as the legacy `on_ok` did by
    /// closing before it returned; what differs per action is the request the loop then performs.
    fn activate<H: AppLike>(&mut self, elem: u32, fx: &mut Effects<'_, H>) {
        let act = self
            .form
            .index_of_key(RowKey(elem))
            .and_then(|i| self.form.activate(i))
            .and_then(|a| match a {
                Activation::Action(action) => Some(action),
                Activation::Push(never) => match never {},
            });
        // The five that need the LOOP: three flip `app.route` after an `auth` call, one presents
        // another surface (whose `Style` is the application's to choose, not a screen's), and one
        // reaches `crate::lab`. None of them is expressible as a `Fx::Nav`, which is why they are
        // requests rather than effects a screen performs itself (§2.1, §14).
        let req = act.map(|act| match act {
            Action::Ott => LoopReq::AccountOtt,
            Action::ChangeProfile => LoopReq::AccountChangeProfile,
            Action::SignIn => LoopReq::AccountSignIn,
            Action::SignOut => LoopReq::AccountSignOut,
            Action::Settings => LoopReq::AccountSettings,
            Action::SendDiagnostics => LoopReq::AccountSendDiagnostics,
        });
        if let Some(req) = req {
            fx.push(Fx::App(AppFx::Loop(req)));
        }
        fx.push(Fx::Nav(NavOp::Dismiss(self.entry)));
    }

    fn activate_plex<H: AppLike>(&mut self, elem: u32, fx: &mut Effects<'_, H>) {
        let Some((_, row)) = self.plex_rows.iter().enumerate().find(|(i, row)| row.key(*i) == elem)
            .map(|(i, row)| (i, row.clone())) else { return };
        let req = match row {
            PlexRow::Profile => LoopReq::AccountChangeProfile,
            PlexRow::MyLists => LoopReq::AccountWatchlist,
            PlexRow::Search => LoopReq::AccountSearch,
            PlexRow::Home => LoopReq::AccountHome,
            PlexRow::Library { target, .. } => LoopReq::AccountLibrary(target),
        };
        fx.push(Fx::App(AppFx::Loop(req)));
        fx.push(Fx::Nav(NavOp::Dismiss(self.entry)));
    }

    /// The menu's popover: its morph, read by the tests that hold it to the scrim's clock.
    pub fn popover(&self) -> &Popover {
        &self.popover
    }

    /// The highlighted row, for the focus probe — a READ of the cursor the engine moves.
    pub fn sel(&self) -> i32 {
        if ott_ui::theme::plex_ui() { return self.plex_selected as i32; }
        self.form.table.sel
    }
}

impl<H: AuthLike> Machine<H> for AccountMenuScreen {
    type Ev = ScreenEvent<H>;
    fn step(&mut self, ev: &Self::Ev, cx: &Cx<'_, H>, fx: &mut Effects<'_, H>) -> Handled {
        let switch_refused = H::auth(cx).0.switch_refused;
        match ev {
            ScreenEvent::Mount => {
                // the origin is the chip's LIVE drawn rect, handed in before every draw (`opener_rect`)
                self.popover.open_from(None);
                self.build(switch_refused);
                self.build_plex(H::sidebar_directory(cx));
            }
            // However the surface was dismissed (BACK, a pick, the host's own press), the panel
            // runs the morph back into the chip.
            ScreenEvent::Closing => self.popover.dismiss(),
            ScreenEvent::Tick(tick) => {
                self.popover.update(tick.dt());
                if self.session_watch.changed() || switch_refused != self.switch_refused {
                    self.built = false;
                }
                if !self.built {
                    self.build(switch_refused);
                    if self.built { fx.invalidate(ott_machine::present::Provenance::Landing(ott_machine::machine::MachineId::Session)); }
                }
                self.build_plex(H::sidebar_directory(cx));
                self.form.table.sel = cx
                    .focus
                    .current
                    .filter(|key| key.entry == self.entry)
                    .and_then(|key| self.form.index_of_key(RowKey(key.elem)).map(|row| row as i32))
                    .unwrap_or(self.form.table.sel);
                if ott_ui::theme::plex_ui() {
                    self.plex_selected = cx.focus.current.and_then(|key| self.plex_rows.iter().enumerate()
                        .find(|(i, row)| key.entry == self.entry && row.key(*i) == key.elem).map(|(i, _)| i))
                        .unwrap_or(self.plex_selected.min(self.plex_rows.len().saturating_sub(1)));
                }
                self.form.table.update(tick.dt(), self.frame(cx.measure).h);
            }
            ScreenEvent::FocusMoved { to, .. } => {
                if ott_ui::theme::plex_ui() {
                    if let Some(row) = self.plex_rows.iter().enumerate().position(|(i, r)| r.key(i) == to.elem) { self.plex_selected = row; }
                } else if let Some(row) = self.form.index_of_key(RowKey(to.elem)) { self.form.table.sel = row as i32; }
            }
            ScreenEvent::Activate(elem) => if ott_ui::theme::plex_ui() { self.activate_plex(*elem, fx) } else { self.activate(*elem, fx) },
            ScreenEvent::PressCommit(_) => {
                if let Some(key) = cx.focus.current {
                    if ott_ui::theme::plex_ui() { self.activate_plex(key.elem, fx); }
                    else { self.activate(key.elem, fx); }
                }
            }
            ScreenEvent::Input(input) => {
                if let InputKind::Key {
                    key: Key::Back,
                    edge: Edge::Down,
                    ..
                } = input.kind
                {
                    fx.push(Fx::Nav(NavOp::Dismiss(self.entry)));
                    return Handled::Yes;
                }
            }
            _ => {}
        }
        Handled::No
    }
}

impl<H: AppLike> Focusable<H> for AccountMenuScreen {
    fn groups(&self, cx: &Cx<'_, H>, out: &mut Vec<GroupSpec>) {
        if ott_ui::theme::plex_ui() {
            out.push(GroupSpec { id: GroupId(0), kind: GroupKind::Column, seat: Seat::Remembered,
                reachable: AxisMask::BOTH, edge: [EdgeRule::Stop; 4], extent: self.frame(cx.measure),
                len: self.plex_rows.len(), elem: ElemKind::Bare });
            return;
        }
        out.push(GroupSpec {
            id: GroupId(0),
            kind: GroupKind::Column,
            seat: Seat::Remembered,
            reachable: AxisMask::BOTH,
            edge: [EdgeRule::Stop; 4],
            extent: self.frame(cx.measure),
            len: self.form.focusable_len(),
            elem: ElemKind::Bare,
        });
    }
    fn group_of(&self, elem: &u32, _: &Cx<'_, H>) -> Option<GroupId> {
        if ott_ui::theme::plex_ui() { return self.plex_rows.iter().enumerate().find(|(i, r)| r.key(*i) == *elem).map(|_| GroupId(0)); }
        self.form.index_of_key(RowKey(*elem)).map(|_| GroupId(0))
    }
    fn neighbour(&self, key: FocusKey<u32>, dir: Dir, _: &Cx<'_, H>) -> Step<u32> {
        if ott_ui::theme::plex_ui() {
            let Some(index) = self.plex_rows.iter().enumerate().position(|(i, r)| r.key(i) == key.elem) else { return Step::Edge };
            return match dir { Dir::Up if index > 0 => Step::Move(FocusKey { entry: self.entry, elem: self.plex_rows[index - 1].key(index - 1) }),
                Dir::Down if index + 1 < self.plex_rows.len() => Step::Move(FocusKey { entry: self.entry, elem: self.plex_rows[index + 1].key(index + 1) }), _ => Step::Edge };
        }
        let delta = match dir {
            Dir::Up => -1,
            Dir::Down => 1,
            _ => return Step::Edge,
        };
        match self.form.step_key(RowKey(key.elem), delta) {
            Some(next) => Step::Move(FocusKey { entry: self.entry, elem: next.0 }),
            None => Step::Edge,
        }
    }
    fn place(&self, elem: &u32, cx: &Cx<'_, H>, _: At) -> Option<Placed> {
        if ott_ui::theme::plex_ui() {
            let index = self.plex_rows.iter().enumerate().position(|(i, r)| r.key(i) == *elem)?;
            let rect = self.plex_row_frame(index)?;
            return Some(Placed { rect, rest_rect: rect, clip: self.frame(cx.measure), index: Some(index as u32) });
        }
        let row = self.form.index_of_key(RowKey(*elem))?;
        let rect = self.form.table.row_frame(self.frame(cx.measure), row as i32)?;
        Some(Placed {
            rect,
            rest_rect: rect,
            clip: self.frame(cx.measure),
            index: Some(row as u32),
        })
    }
    fn reconcile(&self, want: FocusKey<u32>, cx: &Cx<'_, H>) -> FocusKey<u32> {
        if ott_ui::theme::plex_ui() && self.group_of(&want.elem, cx).is_none() {
            return FocusKey { entry: self.entry, elem: self.plex_rows.first().map(|r| r.key(0)).unwrap_or(100) };
        }
        if self.group_of(&want.elem, cx).is_some() {
            want
        } else {
            FocusKey {
                entry: self.entry,
                elem: self.form.opening_key().map_or(0, |k| k.0),
            }
        }
    }
    fn seat(&self, _: GroupId, _: Placed, _: &Cx<'_, H>) -> FocusKey<u32> {
        if ott_ui::theme::plex_ui() { return FocusKey { entry: self.entry, elem: self.plex_rows.get(self.plex_selected).map(|r| r.key(self.plex_selected)).unwrap_or(100) }; }
        FocusKey {
            entry: self.entry,
            elem: self.form.selected_key().map_or(0, |k| k.0),
        }
    }
}

impl<H: AuthLike> Screen<H> for AccountMenuScreen {
    fn locale_changed(&mut self, _epoch: u64) {
        if let Some(inputs) = &self.locale_inputs {
            let (header, form) = account_form(inputs);
            self.header = header;
            self.form.refresh(form);
        }
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
    fn name(&self) -> &'static str {
        crate::registry::word::ACCOUNT
    }
    fn state(&self) -> &dyn LogicalState {
        self
    }
    fn crumb(&self, _: &Cx<'_, H>) -> Option<Cow<'_, str>> {
        None
    }
    /// The CHIP is this menu's opener, like a header pill is the Library menu's: the dispatcher's one
    /// lift pass (`Z::OPENER`, `Dispatcher::lifted_opener`) draws it lit above the dim and the panel,
    /// so the glass grows out from under it. The chip is chrome the bar draws, so it is named as a
    /// bar member rather than a page element.
    fn bar_opener(&self) -> Option<u32> {
        Some(ott_ui::widgets::TAB_KEY_CHIP)
    }
    /// The chip's LIVE drawn rect (the bar's tuck and its unfurl included): the rect the morph starts
    /// and ends on, re-read every frame, so a chip that moves while the menu opens or closes is
    /// followed (the Watchlist tucks the bar). The panel's settled placement is its own.
    fn opener_rect(&mut self, drawn: ott_ui::Rect) {
        self.popover.track_opener(drawn);
    }
    /// The modal dim: the COMPACT role, as every menu hung off a chip: how dark the page goes behind
    /// this menu, the peak the container ramps with the appear spring (`ModalStack::draw_scrims`).
    fn scrim(&self) -> Scrim {
        Scrim::dim(if ott_ui::theme::plex_ui() { ott_ui::theme::underlay::DIM_SHEET } else { ott_ui::theme::underlay::DIM_COMPACT })
    }
    fn prepare(&mut self, _: &mut Budget, _: &Cx<'_, H>) {}
    fn draw(&mut self, f: &mut DrawFrame<'_, '_, H>) {
        let p = f.painter.alpha(f.page_alpha);
        let measure = f.measure;
        let r = self.frame(measure);
        if ott_ui::theme::plex_ui() {
            let p = f.painter.alpha(f.page_alpha);
            p.rrect(r, 16.0, 16.0, [0.0, 0.0, 0.0, 1.0]);
            p.text(self.header.as_ptr() as *const std::ffi::c_char, 141.0, 101.0,
                ott_ui::theme::size::BODY, ott_ui::theme::TEXT_PRIMARY, 0, 0);
            for (index, row) in self.plex_rows.iter().enumerate() {
                let Some(rr) = self.plex_row_frame(index) else { continue };
                let selected = index == self.plex_selected || matches!(row, PlexRow::Library { current: true, .. });
                if selected { p.rrect(Rect::new(64.0, rr.y, 324.0, rr.h), 32.0, 32.0, ott_ui::theme::TEXT_PRIMARY); }
                let ink = if selected { [0.03, 0.03, 0.03, 1.0] } else { ott_ui::theme::TEXT_PRIMARY };
                let icon_rect = if matches!(row, PlexRow::Profile) {
                    p.rrect(Rect::new(77.0, 77.0, 48.0, 48.0), 24.0, 24.0, ott_ui::theme::TEXT_SECONDARY);
                    Rect::new(87.0, 87.0, 28.0, 28.0)
                } else {
                    Rect::new(77.0, rr.y + 18.0, 28.0, 28.0)
                };
                ott_ui::icons::draw(p, row.icon(), icon_rect, ink);
                if !matches!(row, PlexRow::Profile) {
                    p.text(row.label().as_ptr() as *const std::ffi::c_char, 121.0, rr.y + 40.0,
                        ott_ui::theme::size::BODY, ink, 0, 0);
                } else {
                    ott_ui::icons::draw(p, ott_ui::icons::Icon::Chevron,
                        Rect::new(356.0, rr.y + 20.0, 20.0, 20.0), ott_ui::theme::TEXT_PRIMARY);
                }
                if index == 3 {
                    p.text(ott_platform::i18n::msg::browse_library_title().as_ptr() as *const std::ffi::c_char,
                        80.0, 365.0, ott_ui::theme::size::CAPTION, ott_ui::theme::TEXT_TERTIARY, 0, 0);
                    p.rect(Rect::new(80.0, 372.0, 292.0, 1.0), 0.0,
                        [0.14, 0.14, 0.14, 1.0], [0.14, 0.14, 0.14, 1.0], 0.0);
                }
                let elem = row.key(index);
                if let Some(placed) = <Self as Focusable<H>>::place(self, &elem, f.cx, At::Drawn) {
                    f.stop(p, Stop { key: FocusKey { entry: self.entry, elem }, rect: placed.rect,
                        rest_rect: placed.rest_rect, clip: placed.clip, hover: Hover::Focus,
                        activate: Activate::Immediate });
                }
            }
            return;
        }
        // The glass and the rows ride the MORPH (`Popover::panel` / `morph_rows`), not the
        // container's appear: the panel begins and ends as the chip it grows from.
        let m = self.popover.content_painter_on(f.painter, 0.0);
        self.popover.panel(m, r, PANEL_RAD, f.underlay, ott_ui::widgets::Ground::Menu);
        ott_ui::profile::phase("glass.foreground", || {
            self.popover.morph_rows(m, r, PANEL_RAD, |m| self.form.table.draw(m, r, measure));
        });
        for elem in (0..self.form.table.n_rows() as usize).filter_map(|i| self.form.key_at(i).map(|k| k.0)) {
            if let Some(placed) = <Self as Focusable<H>>::place(self, &elem, f.cx, At::Drawn) {
                f.stop(
                    p,
                    Stop {
                        key: FocusKey {
                            entry: self.entry,
                            elem,
                        },
                        rect: placed.rect,
                        rest_rect: placed.rest_rect,
                        clip: placed.clip,
                        hover: Hover::Focus,
                        activate: Activate::Immediate,
                    },
                );
            }
        }
    }
    fn render(&self) -> RenderStrategy {
        RenderStrategy::Page
    }
}

impl LogicalState for AccountMenuScreen {
    fn write(&self, c: &mut Canon) {
        c.str(&self.header).seq(if ott_ui::theme::plex_ui() { self.plex_rows.len() } else { self.form.focusable_len() });
        if ott_ui::theme::plex_ui() {
            for (i, row) in self.plex_rows.iter().enumerate() { c.u32(row.key(i)); }
            c.u32(self.plex_selected as u32);
            return;
        }
        for i in 0..self.form.table.n_rows() as usize {
            if let Some(key) = self.form.key_at(i) {
                c.u32(key.0);
            }
        }
        c.u32(self.form.table.sel as u32);
        self.form.table.write_motion(c);
    }
    fn probe(&self, out: &mut String) {
        out.push_str("account_menu");
    }
}

/// The (account state → header + rows) table, which is the whole of this module's history: the
/// words the menu says about the user, and the actions it maps them to.
///
/// All eleven moved by NAME from `ui/account_menu.rs` (restructure phase 10). They drive the pure
/// functions — `Session::account`, [`account_form`] and the [`FormTable`] lookups over it (a press resolves by row identity, never by position) — with sessions built in the test,
/// so they touch no global and need no lock; the seventh drives the live `session::set_current`
/// and takes `ott_base::testlock::serial()` for its whole body.
#[cfg(test)]
mod tests {
    use super::*;
    use ott_plex::plex::session::{HomeUserRef, ServerRef, Session, UserRef};

    /// The action of every row, in order — read back off the built form, the one place row order lives.
    fn ids(form: Form<Action, Action, Infallible>) -> Vec<Action> {
        let mut t = FormTable::<Action, Action, Infallible>::new(crate::registry::BAND);
        t.set(form, None);
        (0..t.table.n_rows() as usize).filter_map(|i| t.id_at(i).copied()).collect()
    }
    fn rows_of(acc: &Account, switch_refused: bool) -> Vec<Action> {
        ids(account_form(&AccountInputs::of(acc, switch_refused)).1)
    }
    fn menu_rows(menu: &AccountMenuScreen) -> Vec<Action> {
        (0..menu.form.table.n_rows() as usize).filter_map(|i| menu.form.id_at(i).copied()).collect()
    }

    /// N4: the account menu is a compact menu hanging off a chip, the same object as the card menu
    /// and the Library / Watchlist Sort & Filter menus, so it darkens the page by their ONE weight
    /// (it read 28% beside their 20% under the SHEET role, which is for a surface that takes a
    /// side of the screen).
    #[test]
    fn the_account_menu_dims_the_page_by_the_compact_menus_one_weight() {
        let menu = AccountMenuScreen::new(EntryId(1));
        let scrim = <AccountMenuScreen as Screen<MenuHost>>::scrim(&menu);
        assert_eq!(scrim.alpha, ott_ui::theme::underlay::DIM_COMPACT);
    }

    /// A host whose only view is the Session publication — the one fact the menu reads off it.
    struct MenuHost;
    impl ott_machine::machine::Host for MenuHost {
        type Arg = super::super::family::SettingsPage;
        type Fx = AppFx;
        type Msg = crate::registry::AppMsg;
        type Elem = u32;
        type Views<'a> = ott_session::auth::SessionRead<'a>;
        type Init = super::super::family::NoInit;
        type Memory = ();
    }
    impl AuthLike for MenuHost {
        fn auth<'a>(cx: &Cx<'a, Self>) -> ott_session::auth::SessionRead<'a> {
            cx.views
        }
    }

    fn published(switch_refused: bool) -> ott_session::auth::owner::SessionSnapshot {
        ott_session::auth::owner::SessionSnapshot {
            flow_epoch: 0, phase: ott_session::auth::Phase::Ready, qr_generation: 0,
            code: std::sync::Arc::from(""), png: std::sync::Arc::from(Vec::<u8>::new()),
            code_replaced: false, users: std::sync::Arc::from(Vec::new()),
            error: std::sync::Arc::from(""), pin_denied: false, profile: None,
            scope: ott_session::auth::owner::ProfileScope(0), delete_leftovers: 0,
            persistence_warning: None, incident: None, link_trouble: false,
            discovery_retry: None, plaintext: None, account: None,
            switch_refused, readout_back_resumes: false,
            origin_cancel: None,
        }
    }

    fn tick(menu: &mut AccountMenuScreen, read: &ott_session::auth::owner::SessionSnapshot) {
        step(menu, read, ScreenEvent::Tick(ott_machine::machine::Tick::default()));
    }

    fn cx_of(read: &ott_session::auth::owner::SessionSnapshot) -> Cx<'_, MenuHost> {
        use ott_machine::machine::{InputOwner, Tick};
        Cx::<MenuHost> {
            views: read.read(),
            tick: Tick::default(), measure: &ott_ui::fixture::FixtureMeasure,
            press: Default::default(), focus: Default::default(),
            owner: InputOwner::Entry(EntryId(0)),
        }
    }

    fn step(menu: &mut AccountMenuScreen, read: &ott_session::auth::owner::SessionSnapshot, ev: ScreenEvent<MenuHost>) {
        use ott_machine::machine::MachineId;
        let cx = cx_of(read);
        let mut out = Vec::new();
        let mut present = ott_machine::present::Present::new();
        let mut fx = Effects::new(&mut out, MachineId::Session, &mut present);
        menu.step(&ev, &cx, &mut fx);
    }

    /// The glass this frame: the panel ground (a `rect_rimmed`, tag 8, on a host with no frozen
    /// field) the surface drew, `Rect::default()` when it drew none.
    fn glass(menu: &mut AccountMenuScreen, read: &ott_session::auth::owner::SessionSnapshot) -> Rect {
        let cx = cx_of(read);
        ott_ui::draw_census::capture(|| {
            let mut f = DrawFrame::new(&cx, ott_ui::Painter::recording());
            Screen::<MenuHost>::draw(menu, &mut f);
        })
        .into_iter()
        .find_map(|(tag, r)| (tag == 8).then_some(r))
        .unwrap_or_default()
    }

    /// **The profile menu GROWS out of the chip it opened from** (design review S11), as every other
    /// header menu does (`Popover::morphing` + `open_from`, the Library's and the Watchlist's one
    /// morph path): the chip is what the host lifts above the dim, and the glass begins as its
    /// surround and ends as the panel. Red while the panel was laid at its final rect on its first
    /// frame and only faded in: three frames in, the glass is still the chip's size or a little
    /// over, and the settled panel is exactly `frame()`. A BACK runs the same morph in reverse and
    /// lands on the chip.
    #[test]
    fn the_panel_grows_out_of_the_chip_and_settles_on_its_frame() {
        use ott_machine::machine::Tick;
        let _serial = ott_base::testlock::serial();
        let _session = ott_plex::plex::session::TempSession::new("account-menu-grows");
        ott_plex::plex::session::save(&local(Session { client_id: "synthetic-client".into(),
            account_token: "synthetic-token".into(), ..Default::default() }));
        let read = published(false);
        let mut menu = AccountMenuScreen::new(EntryId(0));
        step(&mut menu, &read, ScreenEvent::Mount);
        // the dispatcher hands the surface the chip's live drawn rect before every draw
        // (`Screen::opener_rect`); this rig has no dispatcher, so it plays that part
        <AccountMenuScreen as Screen<MenuHost>>::opener_rect(&mut menu, ott_ui::widgets::chip_cap(0.0, 0.0));
        let settled = menu.frame(&ott_ui::fixture::FixtureMeasure);
        assert!(settled.w > 120.0 && settled.h > 120.0, "rig: the menu built its rows ({settled:?})");
        let mut ms = 0;
        for _ in 0..3 {
            ms += 16;
            step(&mut menu, &read, ScreenEvent::Tick(Tick { ms, dt_us: 16_667 }));
        }
        let early = glass(&mut menu, &read);
        assert!(
            early.w < settled.w - 20.0 && early.h < settled.h - 20.0,
            "three frames into the open the panel is still growing out of the chip ({early:?}), \
             not laid at its final {settled:?}"
        );
        for _ in 0..90 {
            ms += 16;
            step(&mut menu, &read, ScreenEvent::Tick(Tick { ms, dt_us: 16_667 }));
        }
        let end = glass(&mut menu, &read);
        assert!(
            (end.x - settled.x).abs() < 0.5 && (end.y - settled.y).abs() < 0.5
                && (end.w - settled.w).abs() < 0.5 && (end.h - settled.h).abs() < 0.5,
            "the settled panel is the frame {settled:?}, drew {end:?}"
        );
        // BACK (or any dismissal) runs the morph home: a few frames into the close the glass is
        // already most of the way back to the chip.
        step(&mut menu, &read, ScreenEvent::Closing);
        for _ in 0..3 {
            ms += 16;
            step(&mut menu, &read, ScreenEvent::Tick(Tick { ms, dt_us: 16_667 }));
        }
        let closing = glass(&mut menu, &read);
        assert!(closing.w < settled.w - 20.0 && closing.h < settled.h - 20.0,
            "three frames into the close the panel is shrinking into the chip ({closing:?})");
    }

    /// #132's dead end, not led into: once the Session KNOWS switching is unavailable for the
    /// identity in use (plex.tv refused its roster with nothing cached, or a dev-token session),
    /// *Change profile* is not offered — hidden, the idiom this menu already uses for a server-only
    /// session. No verdict keeps the row: it is what asks plex.tv again. A verdict landing while
    /// the menu is open rebuilds it.
    #[test]
    fn a_known_switch_refusal_hides_change_profile_and_no_verdict_keeps_it() {
        let s = local(Session { account_token: "acct".into(), ..Default::default() });
        let acc = s.account(None);
        assert_eq!(rows_of(&acc, true).iter().map(|a| label(*a)).collect::<Vec<_>>(),
            vec!["Settings", "OTT TV", "Sign out"]);
        assert_eq!(rows_of(&acc, false)[0], Action::ChangeProfile);

        let _serial = ott_base::testlock::serial();
        let _session = ott_plex::plex::session::TempSession::new("account-menu-verdict");
        ott_plex::plex::session::save(&s);
        let mut menu = AccountMenuScreen::new(EntryId(0));
        tick(&mut menu, &published(false));
        assert!(menu_rows(&menu).contains(&Action::ChangeProfile), "rig: switching is offered");
        tick(&mut menu, &published(true));
        assert!(!menu_rows(&menu).contains(&Action::ChangeProfile),
            "a verdict landing under an open menu takes the row away");
        assert!(menu_rows(&menu).contains(&Action::SignOut));
    }

    /// **A menu never opens with its focus on a destructive action.** #237 hid *Change profile*
    /// on a refused roster, which left *Sign out* as the first row — and the menu seats its focus on
    /// the first row, so one stray OK signed the user out (seen on the TV). The opening row skips
    /// destructive rows; so does the fallback when the focused row is taken away under an open
    /// menu (the verdict landing while *Change profile* is focused).
    #[test]
    fn a_refused_roster_never_opens_the_menu_on_sign_out() {
        let _serial = ott_base::testlock::serial();
        let _session = ott_plex::plex::session::TempSession::new("account-menu-safe-open");
        ott_plex::plex::session::save(&local(Session { account_token: "acct".into(),
            ..Default::default() }));

        let mut menu = AccountMenuScreen::new(EntryId(0));
        tick(&mut menu, &published(true));
        assert!(!menu_rows(&menu).contains(&Action::ChangeProfile), "rig: the roster was refused");
        assert_eq!(menu_rows(&menu), [Action::Settings, Action::Ott, Action::SignOut], "rig: Sign out is behind Settings");
        assert_ne!(menu.form.selected_id(), Some(&Action::SignOut),
            "the menu opened focused on Sign out");
        assert_eq!(menu.form.selected_id(), Some(&Action::Settings));
        assert_eq!(menu.form.opening_key(), Some(Action::Settings.key()),
            "the focus fallback lands on Sign out");

        // The verdict landing under an open menu whose focus sits on Change profile.
        let mut menu = AccountMenuScreen::new(EntryId(0));
        tick(&mut menu, &published(false));
        assert_eq!(menu.form.selected_id(), Some(&Action::ChangeProfile), "rig");
        tick(&mut menu, &published(true));
        assert_eq!(menu.form.selected_id(), Some(&Action::Settings),
            "a removed row's focus fell onto Sign out");
    }

    fn owner(title: &str) -> HomeUserRef {
        HomeUserRef {
            title: title.to_string(),
            admin: true,
            ..Default::default()
        }
    }
    fn managed(title: &str) -> HomeUserRef {
        HomeUserRef {
            title: title.to_string(),
            ..Default::default()
        }
    }
    #[test]
    fn session_refresh_rebuilds_an_open_account_menu() {
        let _serial = ott_base::testlock::serial();
        let _session = ott_plex::plex::session::TempSession::new("account-menu-refresh");
        let mut saved = local(Session { client_id: "synthetic-client".into(),
            account_token: "synthetic-token".into(), ..Default::default() });
        saved.home_users = vec![HomeUserRef { title: "Synthetic owner".into(), admin: true,
            ..Default::default() }];
        ott_plex::plex::session::install_transient_for_test(true);
        let mut menu = AccountMenuScreen::new(EntryId(0));
        menu.build(false);
        assert!(!menu_rows(&menu).contains(&Action::SignOut));
        ott_plex::plex::session::save(&saved);
        tick(&mut menu, &published(false));
        assert!(menu_rows(&menu).contains(&Action::SignOut));
        assert!(!menu_rows(&menu).contains(&Action::SignIn));
        assert_eq!(menu.header, "Synthetic owner");
    }

    #[test]
    fn session_refresh_preserves_action_identity_when_rows_move() {
        let _serial = ott_base::testlock::serial();
        let _session = ott_plex::plex::session::TempSession::new("account-action-identity");
        let mut menu = AccountMenuScreen::new(EntryId(0));
        menu.build(false);
        let settings_key = Action::Settings.focus_key();
        assert_eq!(menu.form.index_of_key(RowKey(settings_key)), Some(1));
        ott_plex::plex::session::save(&local(Session { client_id: "synthetic-client".into(),
            account_token: "synthetic-token".into(), ..Default::default() }));
        menu.built = false;
        menu.build(false);
        // Sign out arrives LAST behind a rule, so Settings holds its seat — and still its key
        assert_eq!(menu.form.index_of_key(RowKey(settings_key)), Some(1));
        assert!(menu.form.index_of_key(RowKey(Action::SignOut.focus_key())) > Some(1));
        assert_eq!(menu.form.index_of_key(RowKey(Action::SignIn.focus_key())), None,
            "an old Sign in key cannot become the new Sign out action");
    }

    /// A session that can reach its server, i.e. one the app actually boots into Home on.
    fn local(mut s: Session) -> Session {
        s.server = ServerRef {
            address: "192.0.2.10".into(),
            port: 32400,
            token: "srv".into(),
            ..Default::default()
        };
        s
    }
    fn menu(s: &Session, active: Option<&UserRef>) -> (String, Vec<&'static str>) {
        let acc = s.account(active);
        let rows = rows_of(&acc, false);
        (
            acc.name.unwrap_or_else(|| ott_platform::i18n::msg::settings_account_title().to_string()),
            rows.iter().map(|a| label(*a)).collect(),
        )
    }

    /// No session at all: the one honest ACCOUNT action is signing in, with Settings beside it so
    /// privacy, legal and diagnostics remain reachable without an account.
    #[test]
    fn signed_out_profile_menu_does_not_offer_playback_diagnostics() {
        let (name, rows) = menu(&Session::default(), None);
        assert_eq!(name, "Account");
        assert_eq!(rows, vec!["Sign in", "Settings", "OTT TV"]);
    }

    /// THE BUG: a signed-in account with no Plex Home never gets a profile written, so the active
    /// UserRef is empty — which must read as "signed in, unnamed roster entry aside", never as
    /// "signed out". The roster's admin entry is what names it.
    #[test]
    fn signed_in_without_plex_home_is_named_and_never_offered_sign_in() {
        let s = local(Session {
            account_token: "acct".into(),
            home_users: vec![owner("Gleb")],
            ..Default::default()
        });
        let (name, rows) = menu(&s, Some(&UserRef::default()));
        assert_eq!(name, "Gleb");
        assert_eq!(rows, vec!["Change profile", "Settings", "OTT TV", "Sign out"]);
    }

    /// A picked managed profile names the header even though the roster also could.
    #[test]
    fn active_profile_outranks_the_roster_owner() {
        let s = local(Session {
            account_token: "acct".into(),
            home_users: vec![owner("Gleb"), managed("Kid")],
            ..Default::default()
        });
        let active = UserRef {
            title: "Kid".into(),
            ..Default::default()
        };
        let (name, rows) = menu(&s, Some(&active));
        assert_eq!(name, "Kid");
        assert_eq!(rows, vec!["Change profile", "Settings", "OTT TV", "Sign out"]);
    }

    /// The roster hop looks for a NAMED entry, admin first: an admin tile that happens to carry an
    /// empty title must not swallow the name sitting behind it (find-then-filter, the very shape of
    /// bug this change exists to remove).
    #[test]
    fn an_unnamed_admin_does_not_hide_a_named_roster_entry() {
        let s = local(Session {
            account_token: "acct".into(),
            home_users: vec![owner(""), managed("Kid")],
            ..Default::default()
        });
        assert_eq!(menu(&s, Some(&UserRef::default())).0, "Kid");
    }

    /// An empty roster is UNKNOWN, not "no profiles" (a failed fetch persists an empty vec), so the
    /// row that re-fetches it stays — hiding it would strand a Plex Home created later.
    #[test]
    fn unknown_roster_keeps_the_switch_row_and_says_account() {
        let s = local(Session {
            account_token: "acct".into(),
            ..Default::default()
        });
        let (name, rows) = menu(&s, Some(&UserRef::default()));
        assert_eq!(name, "Account");
        assert_eq!(rows, vec!["Change profile", "Settings", "OTT TV", "Sign out"]);
    }

    /// A server-only session (no plex.tv token) is still signed IN — it is streaming — but cannot
    /// switch profiles, because the roster and per-user tokens both come from plex.tv. Only a
    /// legacy/hand-written auth.json reaches this today (`login_thread` stores the account token
    /// before discovery), which is exactly why it is pinned rather than assumed away.
    #[test]
    fn server_only_session_can_sign_out_but_not_switch() {
        let s = local(Session {
            user: UserRef {
                title: "Gleb".into(),
                ..Default::default()
            },
            ..Default::default()
        });
        let (name, rows) = menu(&s, None);
        assert_eq!(name, "Gleb");
        assert_eq!(rows, vec!["Settings", "OTT TV", "Sign out"]);
    }

    /// The seam the mount actually uses: the crate-global active profile really does reach the
    /// header, and clearing it (sign-out) really does fall back through the persisted session.
    /// Takes `testlock::serial()` for the whole test — the publication resource is process-global.
    #[test]
    fn the_live_profile_global_feeds_the_header() {
        let _serial = ott_base::testlock::serial();
        let restore = ott_plex::plex::session::current_snapshot();
        let s = local(Session {
            account_token: "acct".into(),
            home_users: vec![owner("Gleb"), managed("Kid")],
            ..Default::default()
        });
        ott_plex::plex::session::publish_profile_for_test(Some(UserRef {
            title: "Kid".into(),
            ..Default::default()
        }), 41);
        let picked = menu(&s, ott_plex::plex::session::current().as_ref()).0;
        ott_plex::plex::session::publish_profile_for_test(None, 42);
        let cleared = menu(&s, ott_plex::plex::session::current().as_ref()).0;
        ott_plex::plex::session::publish_profile_for_test(restore.user.clone(), restore.generation);
        assert_eq!(picked, "Kid");
        assert_eq!(cleared, "Gleb");
    }

    /// **The chip and the menu, on one account state.** The chip used to answer this from
    /// `current().title.is_empty()` and so told a signed-in owner with no Plex Home to sign in; the
    /// menu behind that same press already headed itself "Gleb" and offered "Sign out". One
    /// resolver now, and this is the test that says the two agree.
    #[test]
    fn the_chip_and_its_menu_say_the_same_thing_about_the_account() {
        // THE BUG: single-user account, empty active profile, named by the roster's admin entry
        let s = local(Session {
            account_token: "acct".into(),
            home_users: vec![owner("Gleb")],
            ..Default::default()
        });
        let acc = s.account(Some(&UserRef::default()));
        assert_eq!(chip_label(&acc), "Gleb");
        assert_eq!(
            chip_label(&acc),
            menu(&s, Some(&UserRef::default())).0,
            "chip and header, one name"
        );
        assert!(
            !rows_of(&acc, false).contains(&Action::SignIn),
            "…and the menu never offered Sign in"
        );

        // signed in, no roster has ever landed: a missing NAME, not a missing user
        let nameless = local(Session {
            account_token: "acct".into(),
            ..Default::default()
        })
        .account(None);
        assert_eq!(chip_label(&nameless), ott_platform::i18n::msg::settings_account_title());

        // Signed out: the chip says exactly what the ACCOUNT row behind it says. That row is
        // first, and the assertion is on `[0]` rather than on the whole set — the set also carries
        // Settings, which is not an account action and which the chip has never claimed to speak
        // for.
        let out = Session::default().account(None);
        assert_eq!(chip_label(&out), label(Action::SignIn));
        assert_eq!(rows_of(&out, false)[0], Action::SignIn);
    }

    /// Settings is about the SOFTWARE rather than the account and is offered in every state.
    #[test]
    fn the_rows_that_need_no_account_are_offered_in_every_account_state() {
        // LG's Privacy Guideline requires the privacy notice to be reachable IN the app, and the
        // one state where it is easiest to forget is signed OUT — where someone who cannot get past
        // the QR screen has still received a copy of this software. Asserted across every row set
        // rather than on one, because `account_form` has a row set per account state and most of them
        // are the easy ones.
        for s in [
            Session::default(),
            local(Session {
                account_token: "acct".into(),
                ..Default::default()
            }),
            local(Session::default()),
        ] {
            let rows = rows_of(&s.account(None), false);
            assert!(
                rows.contains(&Action::Settings),
                "no Settings row in {rows:?}"
            );
        }
    }

    #[test]
    fn settings_is_reachable_in_every_account_state() {
        for s in [
            Session::default(),
            local(Session {
                account_token: "acct".into(),
                ..Default::default()
            }),
            local(Session::default()),
        ] {
            let rows = rows_of(&s.account(None), false);
            assert!(
                rows.iter().any(|a| label(*a) == "Settings"),
                "no Settings row in {rows:?}"
            );
        }
    }

    /// Every account state names the rows it offers, in order, by identity — and a key the form
    /// does not hold (a stale Sign in after signing in) activates nothing but the dismissal.
    #[test]
    fn each_account_state_offers_its_rows_in_order() {
        assert_eq!(rows_of(&Session::default().account(None), false),
            [Action::SignIn, Action::Settings, Action::Ott]);
        let s = local(Session { account_token: "acct".into(), ..Default::default() });
        assert_eq!(rows_of(&s.account(None), false),
            [Action::ChangeProfile, Action::Settings, Action::Ott, Action::SignOut]);
        assert_eq!(rows_of(&local(Session::default()).account(None), false),
            [Action::Settings, Action::Ott, Action::SignOut]);
    }

    /// **The menu does not head itself with what the chip above it already says** (N-c: "DEMO" over the
    /// panel the chip "DEMO" opened). The head is dropped exactly when it would read as the chip's own
    /// label (`chip_label`); a header the chip does not say stays, and the rows are the same either way.
    #[test]
    fn the_head_is_dropped_only_when_it_repeats_the_chip() {
        let heads = |inputs: &AccountInputs| {
            let (_, form) = account_form(inputs);
            let mut t = FormTable::<Action, Action, Infallible>::new(crate::registry::BAND);
            t.set(form, None);
            t.table.sections.iter().map(|section| section.header.clone()).collect::<Vec<_>>()
        };
        // a named account: the chip says the name, so the menu does not say it again
        let named = local(Session { account_token: "acct".into(), home_users: vec![owner("Gleb")], ..Default::default() });
        let named = named.account(Some(&UserRef::default()));
        assert_eq!(chip_label(&named), "Gleb", "premise: the chip says the name");
        let named_inputs = AccountInputs::of(&named, false);
        assert!(heads(&named_inputs).iter().all(String::is_empty), "named: no head repeats the chip: {:?}", heads(&named_inputs));
        // signed out the chip says "Sign in" and the menu "Account": different words, so the head stays
        let out = Session::default().account(None);
        assert_ne!(chip_label(&out), ott_platform::i18n::msg::settings_account_title(), "premise: the chip says another word");
        assert_eq!(heads(&AccountInputs::of(&out, false)), [ott_platform::i18n::msg::settings_account_title()],
            "signed out: the \"Account\" head stays");
        // the rows are the same with the head or without
        assert_eq!(ids(account_form(&named_inputs).1), rows_of(&named, false));
    }

    /// **Sign out is the last row, behind a separator.** The account menu used to put it one Down
    /// from the landing row; now the rows go to places, a rule closes them, and the one destructive
    /// row ends the menu in EVERY signed-in state (lab diagnostics included).
    #[test]
    fn sign_out_is_last_behind_a_separator() {
        let s = local(Session { account_token: "acct".into(), ..Default::default() });
        for (inputs, why) in [
            (AccountInputs::of(&s.account(None), false), "signed in"),
            (AccountInputs::of(&s.account(None), true), "roster refused"),
            (AccountInputs { lab: true, ..AccountInputs::of(&s.account(None), false) }, "lab build"),
        ] {
            let mut t = FormTable::<Action, Action, Infallible>::new(crate::registry::BAND);
            t.set(account_form(&inputs).1, None);
            let n = t.table.n_rows() as usize;
            assert_eq!(t.id_at(n - 1).copied(), Some(Action::SignOut), "{why}: Sign out is the last row");
            assert!(t.id_at(n - 2).is_none(), "{why}: a separator, not a row, sits above Sign out");
            assert!(t.id_at(n - 3).is_some(), "{why}: and the rows it closes sit above that");
        }
        assert!(!rows_of(&Session::default().account(None), false).contains(&Action::SignOut));
    }

    /// Reordering the form moves no focus key and no behaviour: two forms that differ only in the
    /// order of their rows resolve every key to the same action.
    #[test]
    fn a_reordered_menu_resolves_every_key_to_the_same_action() {
        let table = |reverse: bool| {
            let mut sec = FormSection::new("");
            let mut rows = vec![Action::ChangeProfile, Action::SignOut, Action::Settings];
            if reverse { rows.reverse(); }
            for a in rows { sec = sec.item(a, RowKind::Button, a, action_row(a)); }
            let mut t = FormTable::<Action, Action, Infallible>::new(crate::registry::BAND);
            t.set(Form::new().section(sec), None);
            t
        };
        let (fwd, rev) = (table(false), table(true));
        for a in [Action::ChangeProfile, Action::SignOut, Action::Settings] {
            let act = |t: &FormTable<Action, Action, Infallible>| {
                match t.activate(t.index_of_key(a.key()).unwrap()) {
                    Some(Activation::Action(x)) => x,
                    _ => panic!("{a:?} is an action row"),
                }
            };
            assert_eq!(act(&fwd), a);
            assert_eq!(act(&rev), a);
        }
        assert_ne!(fwd.index_of_key(Action::ChangeProfile.key()), rev.index_of_key(Action::ChangeProfile.key()),
            "rig: the two forms really differ in order");
        assert_eq!(fwd.opening_key(), Some(Action::ChangeProfile.key()));
        assert_eq!(rev.opening_key(), Some(Action::Settings.key()),
            "a reversed menu still never opens on the destructive row");
    }

    /// **Every app-owned run of the account menu fits its panel, in every shipped language.** Built
    /// through the real [`account_form`] over every action the menu can ever offer (the lab-only
    /// diagnostics row included), for a named account (the header is the user's own name, exempt)
    /// and a nameless one (the header is this app's own "Account" word, judged), in the same
    /// compact table `build` draws, at the shared menu cap.
    #[test]
    fn every_app_owned_run_fits_the_panel_in_every_language() {
        use ott_platform::i18n::{language_on_this_thread_for_test, SHIPPED};
        let mut out = Vec::new();
        for language in SHIPPED {
            let _guard = language_on_this_thread_for_test(language);
            for (name, signed_in) in [None, Some("a-managed-profile-with-a-very-long-name")]
                .into_iter()
                .flat_map(|n| [(n, false), (n, true)])
            {
                // the two account states between them offer every row the menu can (the lab-only
                // diagnostics row included), so every label is judged
                let (_, form) = account_form(&AccountInputs {
                    name: name.map(str::to_string), signed_in, can_switch: true, lab: true,
                });
                let mut form_table = FormTable::<Action, Action, Infallible>::new(crate::registry::BAND);
                form_table.table.compact = true;
                form_table.set(form, None);
                let table = &form_table.table;
                let what = format!("{} name={name:?} signed_in={signed_in}", language.tag());
                // Only the nameless menu is app text end to end; a real profile name is server
                // text that may push the hug to the cap, where it ellipsizes.
                if name.is_none() {
                    out.extend(table.menu_cap_failure(&ott_base::fontcov::advances::ShippedMeasure, &what));
                }
                out.extend(table.app_fit_failures(ott_ui::table::MENU_MAX_W, &what));
                out.extend(table.app_fit_failures_hugged(&what));
            }
        }
        ott_ui::table::assert_no_fit_failures(&out);
    }
    #[test]
    fn locale_refresh_preserves_account_actions_and_accepted_name() {
        use ott_platform::i18n::{language_on_this_thread_for_test, Preference, msg};
        let _english = language_on_this_thread_for_test(Preference::En);
        let mut menu = AccountMenuScreen::new(EntryId(8));
        let inputs = AccountInputs { name: Some("Household".into()), signed_in: true, can_switch: true, lab: false };
        let (header, form) = account_form(&inputs);
        menu.header = header; menu.form.set(form, None); menu.locale_inputs = Some(inputs);
        let rows = menu_rows(&menu);
        let selected = menu.form.selected_key();
        let _spanish = language_on_this_thread_for_test(Preference::Es);
        <AccountMenuScreen as Screen<MenuHost>>::locale_changed(&mut menu, 1);
        assert_eq!(menu_rows(&menu), rows);
        assert_eq!(menu.form.selected_key(), selected);
        assert_eq!(menu.locale_inputs.as_ref().unwrap().name.as_deref(), Some("Household"));
        assert!(menu.form.table.sections.iter().flat_map(|s| &s.rows).any(|row| row.label == msg::settings_account_settings()));
    }

}
