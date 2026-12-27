//! The creative inventory screen (`CreativeModeInventoryScreen`): its tabs, pages, tooltips,
//! trash slot, search box and clicks.
use super::*;
use crate::game::api_values::{TryIntoApi, TryIntoEngine, stack_value};
use horizon_client::creative::CatalogEdit;
use mod_api::{
    CreativeModeTabInfo, CreativeModeTabs, CreativeTabEdit, CreativeTabReadError, Identifier,
    LogicalSide,
};
use std::{convert::Infallible, result::Result};

fn api_stacks(items: &[ItemStack]) -> Vec<mod_api::ItemStack> {
    let mut stacks = Vec::with_capacity(items.len());
    stacks.extend(items.iter().filter_map(|stack| stack.try_into_api().ok()));
    stacks
}

/// Convert the borrowed Search list at the host boundary, without copying the engine stacks.
pub(in crate::game) struct CreativeSearchItems<'a>(&'a [ItemStack]);

impl TryIntoApi for CreativeSearchItems<'_> {
    type Api = Vec<mod_api::ItemStack>;
    type Error = Infallible;

    fn try_into_api(&self) -> Result<Self::Api, Self::Error> {
        Ok(api_stacks(self.0))
    }
}

impl Game<'_> {
    /// `CreativeModeInventoryScreen.hasPermissions` (`canUseGameMasterBlocks`
    /// and the Operator Items Tab option) given to `tryRefreshInvalidatedTabs`,
    /// as the screen's constructor and `containerTick` do. When the tabs need
    /// building, each item tab asks the mods for their stacks
    /// (`BuildCreativeModeTabContentsEvent`) before the build takes them.
    pub(in crate::game) fn refresh_creative_tabs(&mut self) {
        let permissions = self.creative_catalog_permissions();
        self.update_creative_catalog(permissions, true);
    }

    fn creative_catalog_permissions(&self) -> bool {
        !self.is_logical_server()
            && self.can_use_game_master_blocks()
            && self.settings.operator_items_tab
    }

    /// Publish the catalog on its owning game thread, never inside a host read
    /// (a Wasm guest cannot dispatch to itself recursively).
    pub(in crate::game) fn refresh_creative_catalog(&mut self) {
        self.update_creative_catalog(self.creative_catalog_permissions(), false);
    }

    fn sync_creative_live_holders(&mut self) {
        let enchantments = Arc::clone(self.item_enchantments());
        self.creative_screen.set_enchantments(enchantments);

        let paintings = self.painting_variants();
        let is_placeable = |id: &str| paintings.placeable.iter().any(|p| p.as_ref() == id);
        if !self
            .creative_screen
            .matches_painting_holders(paintings.all.iter().map(|v| {
                (
                    v.id.as_ref(),
                    v.width,
                    v.height,
                    is_placeable(v.id.as_ref()),
                    v.title.as_ref(),
                    v.author.as_ref(),
                )
            }))
        {
            let holders = paintings
                .all
                .iter()
                .map(|v| horizon_client::creative::PaintingHolder {
                    id: Arc::clone(&v.id),
                    width: v.width,
                    height: v.height,
                    placeable: is_placeable(v.id.as_ref()),
                    title: v.title.clone(),
                    author: v.author.clone(),
                })
                .collect();
            self.creative_screen.set_painting_holders(Some(holders));
        }

        // A missing `#goat_horns` tag holds no horns.
        let items = self.items();
        let horns = items
            .instrument_tag_order
            .get("minecraft:goat_horns")
            .map_or(&[][..], Vec::as_slice);
        if !self
            .creative_screen
            .matches_instrument_holders(horns.iter().map(|id| {
                (
                    id.as_str(),
                    items
                        .instruments
                        .get(id)
                        .and_then(|i| i.description.as_ref()),
                )
            }))
        {
            let holders = horns
                .iter()
                .map(|id| horizon_client::creative::InstrumentHolder {
                    id: id.clone(),
                    description: items
                        .instruments
                        .get(id)
                        .and_then(|i| i.description.clone()),
                })
                .collect();
            self.creative_screen.set_instrument_holders(Some(holders));
        }
    }

    fn update_creative_catalog(&mut self, permissions: bool, legacy: bool) {
        if self.res.rest.get().is_none() || !self.creative_screen.available() {
            return;
        }
        self.sync_creative_live_holders();
        let features = self
            .remote
            .as_ref()
            .map_or(&self.level.enabled_features, |remote| &remote.features);
        if !Arc::ptr_eq(&self.creative_features, features) {
            if self.creative_features.as_ref() != features.as_ref() {
                self.creative_screen.invalidate_catalog();
            }
            self.creative_features = Arc::clone(features);
        }
        self.creative_screen
            .update_catalog_permissions(permissions, &self.pack.names);
        let needs_edits = self.creative_screen.needs_catalog_build(permissions);
        let legacy_tabs = if legacy {
            self.creative_screen.tabs_to_build(permissions)
        } else {
            None
        };
        if !needs_edits && legacy_tabs.is_none() {
            return;
        }
        let added = legacy_tabs.map(|tabs| {
            tabs.into_iter()
                .filter_map(|tab| {
                    let mut items = Vec::new();
                    self.native_build_creative_mode_tab_contents(&tab, permissions, &mut items);
                    (!items.is_empty()).then_some((tab, items))
                })
                .collect()
        });
        let edits = needs_edits.then(|| self.collect_creative_edits(permissions));
        self.creative_screen
            .build_catalog(permissions, added, edits, &self.pack.names);
    }

    fn collect_creative_edits(&self, permissions: bool) -> Vec<(String, Vec<CatalogEdit>)> {
        if !mod_api::__private::listened(mod_api::HookId::EditCreativeModeTabContents) {
            return Vec::new();
        }
        let side = if self.is_logical_server() {
            LogicalSide::Server
        } else {
            LogicalSide::Client
        };
        let items = self.items();
        self.creative_screen
            .catalog_tab_ids()
            .filter_map(|id| {
                if id == "minecraft:op_blocks" && !permissions {
                    return None;
                }
                let tab = Identifier::parse(id).ok()?;
                let mut supplied = Vec::new();
                self.native_edit_creative_mode_tab_contents(&tab, side, permissions, &mut supplied);
                let insert = |stack: &mod_api::ItemStack| {
                    let stack = stack.try_into_engine(items).ok()?;
                    (stack.item.as_ref() != "minecraft:air"
                        && (permissions || !self.creative_screen.operator_only(&stack)))
                    .then_some(stack)
                };
                let edits: Vec<_> = supplied
                    .iter()
                    .filter_map(|edit| {
                        let anchor = |value| stack_value(value).ok();
                        Some(match edit {
                            CreativeTabEdit::Append { stack } => {
                                CatalogEdit::Append(insert(stack)?)
                            }
                            CreativeTabEdit::InsertBefore { anchor: at, stack } => {
                                CatalogEdit::Before(anchor(at)?, insert(stack)?)
                            }
                            CreativeTabEdit::InsertAfter { anchor: at, stack } => {
                                CatalogEdit::After(anchor(at)?, insert(stack)?)
                            }
                            CreativeTabEdit::Remove { stack } => {
                                CatalogEdit::Remove(anchor(stack)?)
                            }
                            _ => return None,
                        })
                    })
                    .collect();
                (!edits.is_empty()).then(|| (id.to_owned(), edits))
            })
            .collect()
    }

    pub(in crate::game) fn creative_search_items(&self) -> CreativeSearchItems<'_> {
        CreativeSearchItems(self.creative_screen.search_items())
    }

    pub(in crate::game) fn creative_tabs(&self) -> Result<CreativeModeTabs, CreativeTabReadError> {
        match self.creative_screen.base_contents() {
            Some(base) => self.creative_snapshot(&base.tabs, &base.search_items),
            None => self.creative_snapshot(
                &self.creative_screen.tabs,
                self.creative_screen.search_items(),
            ),
        }
    }

    pub(in crate::game) fn built_creative_tabs(
        &self,
    ) -> Result<CreativeModeTabs, CreativeTabReadError> {
        if !self.creative_screen.catalog_built() {
            return Err(CreativeTabReadError::Unavailable);
        }
        self.creative_snapshot(
            &self.creative_screen.tabs,
            self.creative_screen.search_items(),
        )
    }

    fn creative_snapshot(
        &self,
        tabs: &[horizon_client::creative::Tab],
        search: &[ItemStack],
    ) -> Result<CreativeModeTabs, CreativeTabReadError> {
        if !self.creative_screen.available() || self.res.rest.get().is_none() {
            return Err(CreativeTabReadError::Unavailable);
        }
        let server = self.is_logical_server();
        let tabs = tabs
            .iter()
            .filter_map(|tab| {
                let id = Identifier::parse(&tab.id).ok()?;
                let icon = tab.icon.try_into_api().ok().or_else(|| {
                    mod_api::__private::item_key("minecraft:stone").map(mod_api::ItemStack::of)
                })?;
                let name = if server {
                    tab.name
                        .as_ref()
                        .map_or_else(|| tab.title.clone(), |(name, _, _)| name.clone())
                } else {
                    self.creative_tab_title(tab)
                };
                let items = if tab.search { search } else { &tab.items };
                Some(CreativeModeTabInfo::new(id, name, icon, api_stacks(items)))
            })
            .collect();
        Ok(CreativeModeTabs::new(tabs))
    }
    pub(super) fn creative_inventory_open(&self) -> bool {
        self.screen == Screen::Creative && self.creative_screen.tab().inventory
    }
    /// An item tab of the creative screen (its ItemPickerMenu).
    pub(super) fn creative_tab_open(&self) -> bool {
        self.screen == Screen::Creative && !self.creative_screen.tab().inventory
    }
    pub(super) fn creative_origin(batch: &HudBatch) -> (f32, f32) {
        batch.centered_origin(Creative::WIDTH, Creative::HEIGHT)
    }
    /// A creative tab's title: `itemGroup.*` for vanilla's; a mod tab's
    /// `itemGroup.<mod>.<name>`, else its `title` as a lang key (a mod's own
    /// `itemGroup.<mod>`), else `title` as English text.
    pub(super) fn creative_tab_title(&self, tab: &horizon_client::creative::Tab) -> String {
        if let Some((name, _, translate)) = &tab.name {
            return if *translate {
                self.translate(name).unwrap_or_else(|| name.clone())
            } else {
                name.clone()
            };
        }
        match horizon_client::creative::item_group_key(&tab.id) {
            Some(key) => self.translate_with_fallback(key, &tab.title),
            None => {
                let own = self.translate_with_fallback(&tab.title, &tab.title);
                self.translate_with_fallback(
                    &format!("itemGroup.{}", tab.id.replace(':', ".")),
                    &own,
                )
            }
        }
    }
    /// Vanilla tooltip: dark box with a purple gradient border, laid out and
    /// drawn like an item tooltip (4 px of padding on every side).
    pub(super) fn tooltip(&self, batch: &mut HudBatch, text: &str, x: f32, y: f32) {
        let atlas = &self.gui.atlas;
        let lines = vec![(horizon_client::text::Text::literal(text), u32::MAX)];
        let screen = (batch.width, batch.height);
        let Some(at) = self.tooltip_pre(batch, None, &lines, &[], (x, y), screen) else {
            return;
        };
        let (x, y, w, h) = Self::tooltip_geometry(atlas, &lines, at, screen, [0.0; 2]);
        self.tooltip_box(batch, None, x, y, w, h);
        Self::tooltip_text(batch, atlas, &lines, x, y);
    }
    /// `CreativeModeInventoryScreen.getTooltipFromContainerItem`: the lines
    /// that follow the item's name, none for a category tab's own grid slots
    /// (`grid`): the names of the tabs containing the stack, in blue, then on
    /// the search tab's grid the tags a `#` search shows, in dark purple.
    pub(super) fn creative_tooltip_tabs(
        &self,
        stack: &ItemStack,
        grid: bool,
    ) -> Vec<(horizon_client::text::Text, u32)> {
        let screen = &self.creative_screen;
        let tab = screen.tab();
        let category = !tab.search && !tab.inventory;
        if !horizon_client::creative::tooltip_lists_tabs(category, grid) {
            return Vec::new();
        }
        let blue = rgba(85, 85, 255, 255);
        let dark_purple = rgba(170, 0, 170, 255);
        let mut lines: Vec<(horizon_client::text::Text, u32)> = screen
            .tabs_containing(stack)
            .into_iter()
            .map(|i| {
                let title = self.creative_tab_title(&screen.tabs[i]);
                (horizon_client::text::Text::literal(title), blue)
            })
            .collect();
        if tab.search && grid {
            for tag in screen.search_tag_lines(stack) {
                lines.push((horizon_client::text::Text::literal(tag), dark_purple));
            }
        }
        lines
    }
    /// `CreativeModeInventoryScreen.extractRenderState`: item slots share the
    /// container screen's hover target for their highlight and tooltip.
    pub(super) fn draw_creative(&mut self, batch: &mut HudBatch) {
        let cursor = self.cursor.pixel();
        // CreativeModeInventoryScreen: `CommonComponents.EMPTY` for a title.
        screen_info::begin_container("creative");
        // The search indexes the normal creative tooltip - mod edits
        // included - when a mod reshapes tooltips. Built once until the
        // catalog, language or enchantment registry changes (Creative
        // clears the cache at those points), not on every frame.
        if self.creative_screen.tab().search
            && self.creative_screen.search_tooltip_lines_stale()
            && self.tooltip_text_hooks_listened()
        {
            let stacks: Vec<_> = self.creative_screen.search_items().to_vec();
            let lines: Vec<Vec<String>> = stacks
                .iter()
                .map(|s| self.creative_search_tooltip_lines(s))
                .collect();
            self.creative_screen.set_search_tooltip_lines(lines);
        }
        let (ox, oy) = Self::creative_origin(batch);
        let selected = self.creative_screen.selected;
        // Only what is drawn of the tabs: their stacks stay where they are.
        let tabs = self.creative_screen.tab_headers();
        let Some(tab) = tabs.get(selected.min(tabs.len().saturating_sub(1))) else {
            return;
        };
        let tab_sprite = |t: &horizon_client::creative::Tab, on: bool| {
            format!(
                "gui/sprites/container/creative_inventory/tab_{}_{}_{}",
                if t.top { "top" } else { "bottom" },
                if on { "selected" } else { "unselected" },
                t.column + 1
            )
        };
        if horizon_client::widgets::narrating() {
            // The creative tabs, narrated by name and place, as the recipe
            // book's are (26.4).
            let total = tabs.len().to_string();
            for (i, t) in tabs.iter().enumerate() {
                if !self.creative_screen.on_page(t) {
                    continue;
                }
                let (tx, ty) = Creative::tab_position(t);
                let title = self.creative_tab_title(t);
                let index = (i + 1).to_string();
                let pos = horizon_client::screen_narrator::translate(
                    "narrator.position.tab",
                    &[&index, &total],
                );
                horizon_client::widgets::narratable(|| {
                    horizon_client::widgets::Narratable::button(
                        title.clone(),
                        [ox + tx, oy + ty, 26.0, 32.0],
                        true,
                    )
                    .hint(pos.clone())
                });
            }
        }
        self.render_transparent_background("creative", batch);
        // Unselected tabs behind the panel, then the panel, then the selected tab.
        for (i, t) in tabs.iter().enumerate() {
            if i != selected && self.creative_screen.on_page(t) {
                let (tx, ty) = Creative::tab_position(t);
                batch.sprite(&self.gui.atlas, &tab_sprite(t, false), ox + tx, oy + ty);
                let mouse = (cursor.0 - ox, cursor.1 - oy);
                if Creative::tab_wants_hand(t, false, mouse) {
                    horizon_client::widgets::request_cursor(
                        horizon_client::widgets::Cursor::PointingHand,
                    );
                }
            }
        }
        // The scrollbar comes after the tabs, so its request wins where they meet.
        let scroll_mouse = (cursor.0 - ox, cursor.1 - oy);
        if let Some(cursor) = self
            .creative_screen
            .scrollbar_cursor(scroll_mouse, &self.pack.names)
        {
            horizon_client::widgets::request_cursor(cursor);
        }
        let background = if tab.search {
            "gui/container/creative_inventory/tab_item_search"
        } else if tab.inventory {
            "gui/container/creative_inventory/tab_inventory"
        } else {
            "gui/container/creative_inventory/tab_items"
        };
        // `CreativeModeInventoryScreen.extractBackground`: the selected tab's original image.
        batch.texture_blit_baked(
            &self.gui.atlas,
            background,
            [ox, oy, Creative::WIDTH, Creative::HEIGHT],
            [0.0; 2],
            [256.0; 2],
        );
        let (tx, ty) = Creative::tab_position(tab);
        batch.sprite(&self.gui.atlas, &tab_sprite(tab, true), ox + tx, oy + ty);
        self.draw_screen_phase(batch, horizon_client::screen_draw::RenderPhase::Background);
        for t in tabs.iter().filter(|t| self.creative_screen.on_page(t)) {
            let (tx, ty) = Creative::tab_position(t);
            self.draw_item(
                batch,
                &t.icon,
                ox + tx + 5.0,
                oy + ty + if t.top { 9.0 } else { 7.0 },
            );
        }
        let atlas = &self.gui.atlas;
        if !tab.inventory {
            let title = self.creative_tab_title(tab);
            batch.text(
                atlas,
                &title,
                ox + 8.0,
                oy + 6.0,
                tab.name
                    .as_ref()
                    .and_then(|n| n.1)
                    .map_or(rgba(64, 64, 64, 255), |c| {
                        rgba((c >> 16) as u8, (c >> 8) as u8, c as u8, 255)
                    }),
                false,
            );
        }
        if tab.search {
            // CreativeModeInventoryScreen: an unbordered EditBox of 50 at (82, 6).
            let search = &mut self.creative_screen.search;
            search.x = ox + 82.0;
            search.y = oy + 6.0;
            search.width = 80.0;
            search.bordered = false;
            search.focused = true;
            search.text_color = u32::MAX;
            search.max_length = clipboard::CREATIVE_SEARCH_CHARS;
            if horizon_client::widgets::narrating() {
                search.message = screen_info::tr("itemGroup.search", &[]);
            }
            let hovered = search.hovered_at(cursor);
            search.draw_hovered(batch, atlas, None, hovered);
        }
        // The hovered stack, and whether it is a grid slot (`CustomCreativeSlot`).
        let mut hovered: Option<(ItemStack, bool)> = None;
        // Use the same padded slot bounds as clicks and the other menus, so
        // highlights and tooltips remain visible between adjacent items.
        let hovered_slot = self.slot_at(batch, cursor.0, cursor.1);
        if tab.inventory {
            self.draw_player_preview(
                batch,
                ox + 73.0,
                oy + 6.0,
                ox + 105.0,
                oy + 49.0,
                20.0,
                0.0625,
            );
            let trash = Self::creative_trash_hovered(batch, cursor);
            let (tx, ty) = Creative::TRASH_POSITION;
            // Destroy Item is no slot of the menu, and is clicked like one.
            horizon_client::widgets::target_as(
                [ox + tx, oy + ty, 16.0, 16.0],
                horizon_client::widgets::Kind::Slot,
            );
            if trash {
                self.draw_slot_highlight(batch, false, ox + tx, oy + ty, None);
            }
            self.draw_hovered_slot_highlight(batch, false, ox, oy);
            self.draw_inventory_slots(batch, ox, oy);
            if trash {
                self.draw_slot_highlight(batch, true, ox + tx, oy + ty, None);
            }
            self.draw_hovered_slot_highlight(batch, true, ox, oy);
        } else {
            let window = self.creative_screen.display_window(&self.pack.names);
            for (slot, (dx, dy)) in Creative::display_slots() {
                horizon_client::widgets::target_as(
                    [ox + dx, oy + dy, 16.0, 16.0],
                    horizon_client::widgets::Kind::Slot,
                );
                let (x, y) = (ox + dx, oy + dy);
                let over = hovered_slot == Some(slot);
                let index = (slot - Creative::DISPLAY) as i32;
                if over {
                    self.draw_slot_highlight(batch, false, x, y, Some(("creative", index)));
                }
                // An empty cell is a slot too: it lights up like a full one.
                let Some(stack) = window.stack(slot) else {
                    if over {
                        self.draw_slot_highlight(batch, true, x, y, Some(("creative", index)));
                    }
                    continue;
                };
                self.draw_item(batch, stack, x, y);
                if horizon_client::widgets::narrating() {
                    // The item, with its column and row in the grid (26.4).
                    let name = self.stack_hover_name(stack);
                    let cell = slot - Creative::DISPLAY;
                    let column = (cell % 9 + 1).to_string();
                    let row = (cell / 9 + 1).to_string();
                    let pos = horizon_client::screen_narrator::translate(
                        "narration.recipe.grid_position",
                        &[&column, &row],
                    );
                    horizon_client::widgets::narratable(|| {
                        horizon_client::widgets::Narratable::text(name.clone(), [x, y, 16.0, 16.0])
                            .hint(pos.clone())
                    });
                }
                if over {
                    self.draw_slot_highlight(batch, true, x, y, Some(("creative", index)));
                    hovered = Some((stack.clone(), true));
                }
            }
            let drag = self.drag_view();
            for c in 0..9 {
                let (x, y) = (ox + 9.0 + c as f32 * 18.0, oy + 112.0);
                horizon_client::widgets::target_as(
                    [x, y, 16.0, 16.0],
                    horizon_client::widgets::Kind::Slot,
                );
                let over = hovered_slot == Some(c);
                if over {
                    self.draw_slot_highlight(batch, false, x, y, Some(("creative", 45 + c as i32)));
                }
                self.draw_slot_item(batch, drag.as_ref(), c, &self.inventory[c], x, y);
                if over {
                    self.draw_slot_highlight(batch, true, x, y, Some(("creative", 45 + c as i32)));
                    hovered = self.inventory[c].clone().map(|s| (s, false));
                }
            }
            let scrollable = self.creative_screen.rows(&self.pack.names) > 5;
            let scroller = if scrollable {
                "gui/sprites/container/creative_inventory/scroller"
            } else {
                "gui/sprites/container/creative_inventory/scroller_disabled"
            };
            batch.sprite(
                &self.gui.atlas,
                scroller,
                ox + Creative::SCROLL_X,
                oy + Creative::SCROLL_Y + self.creative_screen.scroller_offset(),
            );
        }
        let effect_tip = self.draw_inventory_effects(batch, (ox, oy), Creative::WIDTH as i32);
        self.draw_creative_pages(batch, ox, oy);
        let browser_tip = self.draw_mod_browser(batch);
        self.draw_screen_phase(batch, horizon_client::screen_draw::RenderPhase::Foreground);
        self.draw_carried(batch);
        if tab.inventory {
            if Self::creative_trash_hovered(batch, cursor) {
                // `CreativeModeInventoryScreen`: the destroy slot's tooltip is
                // `inventory.binSlot`, not an English literal.
                let destroy = self.translate_with_fallback("inventory.binSlot", "Destroy Item");
                self.tooltip(batch, &destroy, cursor.0, cursor.1);
            } else if let Some(slot) = self.slot_at(batch, cursor.0, cursor.1)
                && let Some(stack) = self.slot_view(slot)
                && self.tooltip_with_carried(&stack)
            {
                let tabs = self.creative_tooltip_tabs(&stack, false);
                self.draw_stack_tooltip_with(batch, &stack, false, cursor.0, cursor.1, tabs);
            }
        } else if let Some((ref item, grid)) = hovered
            && self.tooltip_with_carried(item)
        {
            let tabs = self.creative_tooltip_tabs(item, grid);
            // A `CustomCreativeSlot`: TooltipFlag.asCreative.
            self.draw_stack_tooltip_with(batch, item, grid, cursor.0, cursor.1, tabs);
        }
        if let Some(lines) = effect_tip {
            self.draw_tooltip_lines(batch, &lines, cursor.0, cursor.1);
        }
        // CreativeModeInventoryScreen.checkTabHovering: a tab says its name.
        if let Some(i) = Creative::hovered_tab(&tabs, self.creative_screen.page, (ox, oy), cursor)
            && let Some(t) = tabs.get(i)
        {
            let title = self.creative_tab_title(t);
            self.tooltip(batch, &title, cursor.0, cursor.1);
        }
        if let Some(tooltip) = browser_tip {
            self.draw_mod_browser_tooltip(batch, tooltip);
        }
        #[cfg(target_os = "android")]
        if !tab.inventory && batch.width - (ox + Creative::WIDTH) >= 84.0 {
            let split_on = self.android_touch_controls.settings.creative_split_inventory
                && batch.width - (ox + Creative::WIDTH) >= 184.0;
            if split_on {
                let rx = ox + Creative::WIDTH + 6.0;
                let ry = oy;
                let rw = 176.0;
                let rh = Creative::HEIGHT;
                // Authentic Minecraft #C6C6C6 panel bevel
                batch.fill(&self.gui.atlas, rx - 1.0, ry - 1.0, rw + 2.0, rh + 2.0, 0xFF000000);
                batch.fill(&self.gui.atlas, rx, ry, rw, rh, 0xFFC6C6C6);
                batch.fill(&self.gui.atlas, rx, ry, rw, 2.0, 0xFFFFFFFF);
                batch.fill(&self.gui.atlas, rx, ry, 2.0, rh, 0xFFFFFFFF);
                batch.fill(&self.gui.atlas, rx, ry + rh - 2.0, rw, 2.0, 0xFF555555);
                batch.fill(&self.gui.atlas, rx + rw - 2.0, ry, 2.0, rh, 0xFF555555);

                let draw_slot_bg = |b: &mut HudBatch, atlas: &horizon_client::hud::HudAtlas, sx: f32, sy: f32| {
                    b.fill(atlas, sx - 1.0, sy - 1.0, 18.0, 18.0, 0xFF8B8B8B);
                    b.fill(atlas, sx - 1.0, sy - 1.0, 18.0, 1.0, 0xFF373737);
                    b.fill(atlas, sx - 1.0, sy - 1.0, 1.0, 18.0, 0xFF373737);
                    b.fill(atlas, sx - 1.0, sy + 16.0, 18.0, 1.0, 0xFFFFFFFF);
                    b.fill(atlas, sx + 16.0, sy - 1.0, 1.0, 18.0, 0xFFFFFFFF);
                };

                // Offhand + 4 Armor slots flanking the live 3D Player Preview
                let equip_layout: [(f32, f32, &str, Option<&ItemStack>); 5] = [
                    (rx + 8.0, ry + 26.0, "gui/sprites/container/slot/shield", self.offhand.as_ref()),
                    (rx + 28.0, ry + 8.0, "gui/sprites/container/slot/helmet", self.armor[0].as_ref()),
                    (rx + 28.0, ry + 26.0, "gui/sprites/container/slot/chestplate", self.armor[1].as_ref()),
                    (rx + 88.0, ry + 8.0, "gui/sprites/container/slot/leggings", self.armor[2].as_ref()),
                    (rx + 88.0, ry + 26.0, "gui/sprites/container/slot/boots", self.armor[3].as_ref()),
                ];
                for (sx, sy, icon, stack_opt) in equip_layout {
                    draw_slot_bg(batch, &self.gui.atlas, sx, sy);
                    if let Some(stack) = stack_opt {
                        self.draw_item(batch, stack, sx, sy);
                    } else {
                        batch.sprite(&self.gui.atlas, icon, sx, sy);
                    }
                }
                // Live 3D Player Preview box
                batch.fill(&self.gui.atlas, rx + 48.0, ry + 7.0, 38.0, 44.0, 0xFF000000);
                self.draw_player_preview(
                    batch,
                    rx + 49.0,
                    ry + 8.0,
                    rx + 85.0,
                    ry + 50.0,
                    19.0,
                    0.0625,
                );
                // 2x2 Crafting grid preview slots (display-only) + result slot
                for r in 0..2 {
                    for c in 0..2 {
                        let sx = rx + 114.0 + c as f32 * 18.0;
                        let sy = ry + 8.0 + r as f32 * 18.0;
                        draw_slot_bg(batch, &self.gui.atlas, sx, sy);
                        if let Some(st) = &self.craft_grid[r * 2 + c] {
                            self.draw_item(batch, st, sx, sy);
                        }
                    }
                }
                draw_slot_bg(batch, &self.gui.atlas, rx + 152.0, ry + 17.0);

                // 27 Main Inventory slots (9..36)
                for row in 0..3 {
                    for col in 0..9 {
                        let idx = 9 + row * 9 + col;
                        let sx = rx + 8.0 + col as f32 * 18.0;
                        let sy = ry + 56.0 + row as f32 * 18.0;
                        draw_slot_bg(batch, &self.gui.atlas, sx, sy);
                        if let Some(stack) = &self.inventory[idx] {
                            self.draw_item(batch, stack, sx, sy);
                        }
                    }
                }

                // Bottom bar: 1-Tap: 64 toggle + active item name + Red X Destroy Item button
                let on = self.android_touch_controls.settings.creative_one_tap_stack;
                let (bx, by, bw, bh) = (rx + 8.0, ry + 112.0, 56.0, 16.0);
                batch.fill(&self.gui.atlas, bx, by, bw, bh, if on { 0xFF2E6B36 } else { 0xFF555555 });
                batch.fill(&self.gui.atlas, bx, by, bw, 1.0, if on { 0xFF69D472 } else { 0xFF8B8B8B });
                let lbl = if on { "1-Tap:64" } else { "1-Tap:1" };
                let tw = HudBatch::text_width(&self.gui.atlas, lbl);
                batch.text(
                    &self.gui.atlas,
                    lbl,
                    bx + ((bw - tw) * 0.5).max(2.0),
                    by + 4.0,
                    0xFFFFFFFF,
                    true,
                );
                if let Some(stack) = hovered.as_ref().map(|(s, _)| s).or(self.carried.as_ref()) {
                    let name = self.stack_hover_name(stack);
                    let short_n: String = name.chars().take(13).collect();
                    batch.text(&self.gui.atlas, &short_n, rx + 68.0, ry + 116.0, 0xFF222222, false);
                }
                // Red X Destroy Item slot (matches Starling screenshot)
                let (tx, ty) = (rx + 152.0, ry + 112.0);
                batch.fill(&self.gui.atlas, tx - 1.0, ty - 1.0, 18.0, 18.0, 0xFFD89999);
                batch.fill(&self.gui.atlas, tx - 1.0, ty - 1.0, 18.0, 1.0, 0xFF6E3535);
                batch.fill(&self.gui.atlas, tx - 1.0, ty - 1.0, 1.0, 18.0, 0xFF6E3535);
                batch.fill(&self.gui.atlas, tx - 1.0, ty + 16.0, 18.0, 1.0, 0xFFFFFFFF);
                batch.fill(&self.gui.atlas, tx + 16.0, ty - 1.0, 1.0, 18.0, 0xFFFFFFFF);
                let xw = HudBatch::text_width(&self.gui.atlas, "X");
                batch.text(
                    &self.gui.atlas,
                    "X",
                    tx + (16.0 - xw) * 0.5,
                    ty + 4.0,
                    0xFF220000,
                    false,
                );
            } else {
                // Compact fallback info card on narrow screens or when Split Inventory is OFF
                let px = ox + Creative::WIDTH + 6.0;
                let py = oy + 6.0;
                let pw = (batch.width - px - 6.0).clamp(76.0, 126.0);
                let ph = 86.0;
                batch.fill(&self.gui.atlas, px, py, pw, ph, 0xD8141414);
                batch.fill(&self.gui.atlas, px, py, pw, 1.0, 0xFF8B8B8B);
                batch.fill(&self.gui.atlas, px, py + ph - 1.0, pw, 1.0, 0xFF373737);
                if let Some(stack) = hovered.as_ref().map(|(s, _)| s).or(self.carried.as_ref()) {
                    let name = self.stack_hover_name(stack);
                    let max_chars = ((pw - 10.0) / 5.5).max(10.0) as usize;
                    let short_name: String = name.chars().take(max_chars).collect();
                    batch.text(&self.gui.atlas, &short_name, px + 5.0, py + 7.0, 0xFFFFFF55, true);
                    let qty = format!("x{}", stack.count);
                    batch.text(&self.gui.atlas, &qty, px + 5.0, py + 22.0, 0xFFDDDDDD, true);
                    self.draw_item(batch, stack, px + pw - 22.0, py + 24.0);
                }
                let on = self.android_touch_controls.settings.creative_one_tap_stack;
                let (bx, by, bw, bh) = (px + 5.0, py + ph - 26.0, pw - 10.0, 20.0);
                batch.fill(&self.gui.atlas, bx, by, bw, bh, if on { 0xFF2E6B36 } else { 0xFF454545 });
                let lbl = if on { "1-Tap: 64" } else { "1-Tap: 1" };
                let tw = HudBatch::text_width(&self.gui.atlas, lbl);
                batch.text(
                    &self.gui.atlas,
                    lbl,
                    bx + ((bw - tw) * 0.5).max(2.0),
                    by + 6.0,
                    0xFFFFFFFF,
                    true,
                );
            }
        }
    }
    pub(super) fn creative_trash_hovered(batch: &HudBatch, cursor: (f32, f32)) -> bool {
        let (ox, oy) = Self::creative_origin(batch);
        let (x, y) = Creative::TRASH_POSITION;
        cursor.0 >= ox + x
            && cursor.0 < ox + x + 16.0
            && cursor.1 >= oy + y
            && cursor.1 < oy + y + 16.0
    }
    /// NeoForge's creative page buttons, 20 square, 50 above the screen at
    /// its left and right edges: -1 or 1 for the one at `cursor`, when there
    /// is more than one page.
    pub(super) fn creative_page_button(
        ox: f32,
        oy: f32,
        cursor: (f32, f32),
        pages: u32,
    ) -> Option<i64> {
        if pages <= 1 {
            return None;
        }
        let y = oy - 50.0;
        let inside =
            |x: f32| cursor.0 >= x && cursor.0 < x + 20.0 && cursor.1 >= y && cursor.1 < y + 20.0;
        if inside(ox) {
            Some(-1)
        } else if inside(ox + Creative::WIDTH - 20.0) {
            Some(1)
        } else {
            None
        }
    }
    /// The page buttons and "page / pages" between them.
    pub(super) fn draw_creative_pages(&self, batch: &mut HudBatch, ox: f32, oy: f32) {
        let pages = self.creative_screen.pages();
        if pages <= 1 {
            return;
        }
        let atlas = &self.gui.atlas;
        let y = oy - 50.0;
        for (x, label, step) in [(ox, "<", -1), (ox + Creative::WIDTH - 20.0, ">", 1)] {
            let hover =
                Self::creative_page_button(ox, oy, self.cursor.pixel(), pages) == Some(step);
            let page = self.creative_screen.page as i64 + step;
            let active = (0..pages as i64).contains(&page);
            let sprite = match (active, hover) {
                (false, _) => "gui/sprites/widget/button_disabled",
                (true, true) => "gui/sprites/widget/button_highlighted",
                (true, false) => "gui/sprites/widget/button",
            };
            horizon_client::ui::blit_sprite(batch, atlas, sprite, x, y, 20.0, 20.0, u32::MAX);
            let color = if active {
                u32::MAX
            } else {
                rgba(160, 160, 160, 255)
            };
            let w = HudBatch::text_width(atlas, label);
            batch.text(atlas, label, x + (20.0 - w) / 2.0, y + 6.0, color, true);
        }
        let text = format!("{} / {}", self.creative_screen.page + 1, pages);
        let w = HudBatch::text_width(atlas, &text);
        batch.text(
            atlas,
            &text,
            ox + (Creative::WIDTH - w) / 2.0,
            oy - 44.0,
            u32::MAX,
            true,
        );
    }
    pub(super) fn click_creative(&mut self, right: bool) {
        let cursor = self.cursor.input();
        if self.mod_browser_press(right) {
            return;
        }
        let Some(size) = self
            .renderer
            .as_ref()
            .map(|r| [r.config.width, r.config.height])
        else {
            return;
        };
        let batch = HudBatch::new(size, self.settings.gui_scale_inputs());
        let (ox, oy) = Self::creative_origin(&batch);
        let (cx, cy) = cursor;
        #[cfg(target_os = "android")]
        if !self.creative_inventory_open() && batch.width - (ox + Creative::WIDTH) >= 84.0 {
            let split_on = self.android_touch_controls.settings.creative_split_inventory
                && batch.width - (ox + Creative::WIDTH) >= 184.0;
            if split_on {
                let rx = ox + Creative::WIDTH + 6.0;
                let ry = oy;
                let rw = 176.0;
                let rh = Creative::HEIGHT;
                if cx >= rx && cx < rx + rw && cy >= ry && cy < ry + rh {
                    self.inv_clicks.skip_release();
                    let in_box = |sx: f32, sy: f32, w: f32, h: f32| {
                        cx >= sx && cx < sx + w && cy >= sy && cy < sy + h
                    };
                    // 1-Tap:64 / 1-Tap:1 toggle button
                    if in_box(rx + 8.0, ry + 112.0, 56.0, 16.0) {
                        let s = &mut self.android_touch_controls.settings;
                        s.creative_one_tap_stack = !s.creative_one_tap_stack;
                        let _ = s.save();
                        self.audio.play_button_click();
                        return;
                    }
                    // Red X Destroy Item button
                    if in_box(rx + 152.0, ry + 112.0, 16.0, 16.0) {
                        if self.has_shift_down() {
                            let before = self.player_equipment();
                            self.inventory.fill(None);
                            self.armor.fill(None);
                            self.offhand = None;
                            self.equipment = Default::default();
                            self.player_equipment_changed(&before);
                            self.apply_equipment();
                        } else {
                            self.carried = None;
                        }
                        if self.remote.is_some() {
                            self.send_creative_slots();
                        }
                        self.audio.play_button_click();
                        return;
                    }
                    // Offhand + 4 Armor slots
                    let before = self.player_equipment();
                    let mut equip_hit = false;
                    if in_box(rx + 8.0, ry + 26.0, 16.0, 16.0) {
                        std::mem::swap(&mut self.offhand, &mut self.carried);
                        equip_hit = true;
                    } else if in_box(rx + 28.0, ry + 8.0, 16.0, 16.0) {
                        std::mem::swap(&mut self.armor[0], &mut self.carried);
                        equip_hit = true;
                    } else if in_box(rx + 28.0, ry + 26.0, 16.0, 16.0) {
                        std::mem::swap(&mut self.armor[1], &mut self.carried);
                        equip_hit = true;
                    } else if in_box(rx + 88.0, ry + 8.0, 16.0, 16.0) {
                        std::mem::swap(&mut self.armor[2], &mut self.carried);
                        equip_hit = true;
                    } else if in_box(rx + 88.0, ry + 26.0, 16.0, 16.0) {
                        std::mem::swap(&mut self.armor[3], &mut self.carried);
                        equip_hit = true;
                    }
                    if equip_hit {
                        self.player_equipment_changed(&before);
                        self.apply_equipment();
                        if self.remote.is_some() {
                            self.send_creative_slots();
                        }
                        return;
                    }
                    // 27 Main Inventory slots (9..36)
                    for row in 0..3 {
                        for col in 0..9 {
                            let idx = 9 + row * 9 + col;
                            let sx = rx + 8.0 + col as f32 * 18.0;
                            let sy = ry + 56.0 + row as f32 * 18.0;
                            if in_box(sx, sy, 16.0, 16.0) {
                                if right && let Some(c) = self.carried.as_mut() {
                                    if self.inventory[idx].is_none() {
                                        let mut one = c.clone();
                                        one.count = 1;
                                        self.inventory[idx] = Some(one);
                                        if c.count > 1 {
                                            c.count -= 1;
                                        } else {
                                            self.carried = None;
                                        }
                                    } else if let Some(slot_s) = self.inventory[idx].as_mut()
                                        && slot_s.item == c.item
                                        && slot_s.count < 64
                                    {
                                        slot_s.count += 1;
                                        if c.count > 1 {
                                            c.count -= 1;
                                        } else {
                                            self.carried = None;
                                        }
                                    } else {
                                        std::mem::swap(&mut self.inventory[idx], &mut self.carried);
                                    }
                                } else {
                                    std::mem::swap(&mut self.inventory[idx], &mut self.carried);
                                }
                                if self.remote.is_some() {
                                    self.send_creative_slots();
                                }
                                return;
                            }
                        }
                    }
                    return;
                }
            } else if !right {
                let px = ox + Creative::WIDTH + 6.0;
                let py = oy + 6.0;
                let pw = (batch.width - px - 6.0).clamp(76.0, 126.0);
                let ph = 86.0;
                let (bx, by, bw, bh) = (px + 5.0, py + ph - 26.0, pw - 10.0, 20.0);
                if cx >= bx && cx < bx + bw && cy >= by && cy < by + bh {
                    self.inv_clicks.skip_release();
                    let s = &mut self.android_touch_controls.settings;
                    s.creative_one_tap_stack = !s.creative_one_tap_stack;
                    let _ = s.save();
                    self.audio.play_button_click();
                    return;
                }
            }
        }
        // NeoForge's page buttons, when mods add tabs.
        if let Some(step) =
            Self::creative_page_button(ox, oy, (cx, cy), self.creative_screen.pages())
        {
            // Page buttons are outside the inventory panel; their release must
            // not throw a carried stack, including when the button is disabled.
            self.inv_clicks.skip_release();
            let page = self.creative_screen.page as i64 + step;
            if (0..self.creative_screen.pages() as i64).contains(&page) {
                self.audio.play_button_click();
                self.creative_screen.set_page(page as u32);
                self.refresh_saved_hotbars();
            }
            return;
        }
        // Only the clicked tab's index is needed: cloning the tabs here copied
        // every tab's items on each click, saved hotbars' stacks included.
        let creative = &self.creative_screen;
        let clicked = creative.tabs.iter().position(|t| {
            let (tx, ty) = Creative::tab_position(t);
            creative.on_page(t)
                && cx >= ox + tx
                && cx < ox + tx + 26.0
                && cy >= oy + ty
                && cy < oy + ty + 32.0
        });
        if let Some(i) = clicked {
            select_creative_tab(&mut self.creative_screen, &mut self.inv_clicks, i);
            self.build_screen();
            self.refresh_saved_hotbars();
            self.inv_drag = None;
            self.last_inv_click = None;
            return;
        }
        if self.creative_inventory_open() {
            if Self::creative_trash_hovered(&batch, cursor) {
                if self.has_shift_down() {
                    let before = self.player_equipment();
                    self.inventory.fill(None);
                    self.armor.fill(None);
                    self.offhand = None;
                    self.equipment = Default::default();
                    self.craft_grid[..4].fill(None);
                    self.player_equipment_changed(&before);
                    self.apply_equipment();
                } else {
                    self.carried = None;
                }
                self.inv_drag = None;
                self.inv_clicks = Default::default();
            } else if self.slot_at(&batch, cx, cy).is_some() || self.clicked_outside(&batch) {
                self.inventory_press(right);
            }
            return;
        }
        if !right && self.creative_search_click(ox, oy) {
            return;
        }
        // Holding the scrollbar scrolls as the mouse moves (mouseDragged).
        if !right
            && self
                .creative_screen
                .press_scrollbar(cx - ox, cy - oy, &self.pack.names)
        {
            return;
        }
        if self.slot_at(&batch, cx, cy).is_some() || self.clicked_outside(&batch) {
            self.inventory_press(right);
        }
    }
    /// A click on the search tab's box (`EditBox.onClick`).
    pub(super) fn creative_search_click(&mut self, ox: f32, oy: f32) -> bool {
        if !self.creative_screen.tab().search {
            return false;
        }
        let (x, y, w, h) = (ox + 82.0, oy + 6.0, 80.0, 9.0);
        let (mx, my) = self.cursor.input();
        if mx < x || my < y || mx >= x + w || my >= y + h {
            return false;
        }
        let shift = self.has_shift_down();
        let search = &mut self.creative_screen.search;
        search.x = x;
        search.y = y;
        search.width = w;
        search.click(&self.gui.atlas, mx, shift, false);
        true
    }
}
