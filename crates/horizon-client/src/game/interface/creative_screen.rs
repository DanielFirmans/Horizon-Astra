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

#[cfg(target_os = "android")]
horizon_core::horizon_tls! {
    static CREATIVE_SHIFT: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) };
    static CREATIVE_SELECTED_SLOT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    static CREATIVE_SELECTED_NAME: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    static CREATIVE_SELECTED_ITEM: std::cell::RefCell<Option<ItemStack>> = const { std::cell::RefCell::new(None) };
    static CREATIVE_SPLIT_SLOTS: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
    static CREATIVE_SPLIT_BASE: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static CREATIVE_SPLIT_ITEM: std::cell::RefCell<Option<ItemStack>> = const { std::cell::RefCell::new(None) };
}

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
    #[cfg(target_os = "android")]
    const BEDROCK_SHIFT: f32 = 100.0;
    #[cfg(target_os = "android")]
    pub(super) fn creative_shift_get() -> f32 {
        CREATIVE_SHIFT.with(std::cell::Cell::get)
    }
    #[cfg(target_os = "android")]
    pub(super) fn creative_split_shift(width: f32) -> f32 {
        let max_shift = ((width - Creative::WIDTH) * 0.5).max(0.0);
        Self::BEDROCK_SHIFT.min(max_shift)
    }
    #[cfg(target_os = "android")]
    pub(super) fn creative_split_fit(&self, width: f32) -> bool {
        self.android_touch_controls.settings.creative_split_inventory
            && !self.creative_screen.tab().inventory
            && width >= Self::BEDROCK_SHIFT * 2.0 + Creative::WIDTH
    }
    #[cfg(target_os = "android")]
    pub(super) fn creative_split_origin(batch: &HudBatch, right_panel: bool) -> (f32, f32) {
        let (cx_mid, cy_mid) = batch.centered_origin(Creative::WIDTH, Creative::HEIGHT);
        let shift = Self::creative_split_shift(batch.width);
        if right_panel {
            (cx_mid + shift, cy_mid)
        } else {
            (cx_mid - shift, cy_mid)
        }
    }
    #[cfg(target_os = "android")]
    pub(super) fn bedrock_craft_position(slot: usize) -> Option<(f32, f32)> {
        match slot {
            100 => Some((129.0, 5.0)),
            101 => Some((147.0, 5.0)),
            102 => Some((129.0, 23.0)),
            103 => Some((147.0, 23.0)),
            200 => Some((173.0, 14.0)),
            _ => None,
        }
    }
    #[cfg(target_os = "android")]
    pub(super) fn creative_right_slot_pos(slot: usize) -> Option<(f32, f32)> {
        Self::bedrock_craft_position(slot).or_else(|| Creative::inventory_slot_position(slot))
    }
    #[cfg(target_os = "android")]
    pub(super) fn android_creative_clear_selection() {
        CREATIVE_SELECTED_SLOT.with(|c| c.set(None));
        CREATIVE_SELECTED_NAME.with(|c| *c.borrow_mut() = None);
        CREATIVE_SELECTED_ITEM.with(|c| *c.borrow_mut() = None);
        CREATIVE_SPLIT_SLOTS.with(|c| c.borrow_mut().clear());
        CREATIVE_SPLIT_BASE.with(|c| c.set(0));
        CREATIVE_SPLIT_ITEM.with(|c| *c.borrow_mut() = None);
    }
    #[cfg(target_os = "android")]
    pub(super) fn android_creative_on_right_panel(&self, batch: &HudBatch, p_gui: [f32; 2]) -> bool {
        if !self.creative_split_fit(batch.width) {
            return false;
        }
        let (rx, ry) = Self::creative_split_origin(batch, true);
        p_gui[0] >= rx
            && p_gui[0] < rx + Creative::WIDTH
            && p_gui[1] >= ry
            && p_gui[1] < ry + Creative::HEIGHT
    }
    #[cfg(target_os = "android")]
    pub(super) fn android_creative_on_left_panel(&self, batch: &HudBatch, p_gui: [f32; 2]) -> bool {
        if !self.creative_split_fit(batch.width) {
            return false;
        }
        let (ox, oy) = Self::creative_split_origin(batch, false);
        p_gui[0] >= ox
            && p_gui[0] < ox + Creative::WIDTH
            && p_gui[1] >= oy - 28.0
            && p_gui[1] < oy + Creative::HEIGHT + 28.0
    }
    #[cfg(target_os = "android")]
    pub(super) fn android_creative_on_catalog_grid(&self, batch: &HudBatch, p_gui: [f32; 2]) -> bool {
        if !self.creative_split_fit(batch.width) {
            return false;
        }
        const GRID_MARGIN: f32 = 4.0;
        let (ox, oy) = Self::creative_split_origin(batch, false);
        p_gui[0] >= ox + 8.0 - GRID_MARGIN
            && p_gui[0] < ox + 8.0 + 9.0 * 18.0 + GRID_MARGIN
            && p_gui[1] >= oy + 17.0 - GRID_MARGIN
            && p_gui[1] < oy + 17.0 + 6.0 * 18.0 + GRID_MARGIN
    }
    #[cfg(target_os = "android")]
    pub(super) fn android_creative_catalog_at(&self, batch: &HudBatch, p_gui: [f32; 2]) -> Option<(usize, ItemStack)> {
        if !self.creative_split_fit(batch.width) {
            return None;
        }
        let (ox, oy) = Self::creative_split_origin(batch, false);
        if p_gui[0] < ox + 8.0 || p_gui[0] >= ox + 8.0 + 9.0 * 18.0 || p_gui[1] < oy + 17.0 || p_gui[1] >= oy + 17.0 + 6.0 * 18.0 {
            return None;
        }
        let col = ((p_gui[0] - (ox + 9.0)) / 18.0).floor().clamp(0.0, 8.0) as usize;
        let row = ((p_gui[1] - (oy + 18.0)) / 18.0).floor().clamp(0.0, 5.0) as usize;
        let first_row = self.creative_screen.first_row(&self.pack.names);
        let items = self.creative_screen.items(&self.pack.names);
        let item_idx = (first_row + row) * 9 + col;
        items.get(item_idx).cloned().map(|st| (item_idx, st))
    }
    #[cfg(target_os = "android")]
    pub(super) fn android_creative_right_slot_at(&self, batch: &HudBatch, p_gui: [f32; 2]) -> Option<usize> {
        if !self.creative_split_fit(batch.width) {
            return None;
        }
        let (rx, ry) = Self::creative_split_origin(batch, true);
        let craft_slots = [100usize, 101, 102, 103, 200];
        for slot in craft_slots.into_iter().chain(Creative::inventory_slots()) {
            let Some((dx, dy)) = Self::creative_right_slot_pos(slot) else {
                continue;
            };
            if p_gui[0] >= rx + dx - 1.0
                && p_gui[0] < rx + dx + 17.0
                && p_gui[1] >= ry + dy - 1.0
                && p_gui[1] < ry + dy + 17.0
            {
                return Some(slot);
            }
        }
        // Starling REACH = 11.0 GUI px fallback around slot centers.
        const REACH: f32 = 11.0;
        let mut best: Option<(usize, f32)> = None;
        for slot in craft_slots.into_iter().chain(Creative::inventory_slots()) {
            let Some((dx, dy)) = Self::creative_right_slot_pos(slot) else {
                continue;
            };
            let cx = rx + dx + 8.0 - p_gui[0];
            let cy = ry + dy + 8.0 - p_gui[1];
            if cx.abs() <= REACH && cy.abs() <= REACH {
                let d2 = cx * cx + cy * cy;
                if best.is_none_or(|(_, bd)| d2 < bd) {
                    best = Some((slot, d2));
                }
            }
        }
        best.map(|(s, _)| s)
    }
    #[cfg(target_os = "android")]
    pub(super) fn android_creative_select_catalog(&mut self, item_idx: usize, stack: ItemStack) {
        let name = self.stack_hover_name(&stack);
        CREATIVE_SELECTED_SLOT.with(|c| c.set(Some(item_idx)));
        CREATIVE_SELECTED_NAME.with(|c| *c.borrow_mut() = Some(name));
        CREATIVE_SELECTED_ITEM.with(|c| *c.borrow_mut() = Some(stack));
    }
    #[cfg(target_os = "android")]
    pub(super) fn android_creative_selected_slot() -> Option<usize> {
        CREATIVE_SELECTED_SLOT.with(|c| c.get())
    }
    #[cfg(target_os = "android")]
    pub(super) fn android_creative_selected_item() -> Option<ItemStack> {
        CREATIVE_SELECTED_ITEM.with(|c| c.borrow().clone())
    }
    #[cfg(target_os = "android")]
    pub(super) fn android_creative_place_selected_into(&mut self, slot: usize) -> bool {
        if slot == 200 {
            return false;
        }
        let Some(mut st) = Self::android_creative_selected_item() else {
            return false;
        };
        if (560..564).contains(&slot)
            && !super::menu_clicks::armor_slot_accepts(self.items(), &st, slot)
        {
            return false;
        }
        let max_stack = horizon_client::menu::item_max_stack(
            Some(&self.loop_context),
            self.items(),
            &st,
        )
        .max(1);
        st.count = max_stack;
        let before = (slot >= 560).then(|| self.player_equipment());
        let target = match slot {
            100..104 => &mut self.craft_grid[slot - 100],
            560..564 => &mut self.armor[slot - 560],
            564 => &mut self.offhand,
            0..36 => &mut self.inventory[slot],
            _ => return false,
        };
        match target {
            None => *target = Some(st),
            Some(ex) if ex.item == st.item => {
                ex.count = (ex.count + st.count).min(max_stack);
            }
            Some(_) => {
                // Starling touch_put_back: for a catalog display slot, displaced/leftover goes back to tab (discarded).
                *target = Some(st);
                self.carried = None;
            }
        }
        if let Some(before) = before {
            self.player_equipment_changed(&before);
            self.apply_equipment();
        }
        if self.remote.is_some() {
            self.send_creative_slots();
        }
        true
    }
    /// Starling / vanilla Shift+Click quick-move for right-panel double-tap (< 350ms):
    /// first merges partial matching stacks left-to-right, then fills the leftmost empty slot.
    #[cfg(target_os = "android")]
    pub(super) fn android_creative_quick_move(&mut self, slot: usize) -> bool {
        if slot >= 36 {
            return false;
        }
        let Some(mut moving) = self.inventory[slot].take() else {
            return false;
        };
        let max_stack = horizon_client::menu::item_max_stack(
            Some(&self.loop_context),
            self.items(),
            &moving,
        )
        .max(1);
        let range: std::ops::Range<usize> = if slot < 9 { 9..36 } else { 0..9 };
        let mut changed = false;
        // Pass 1: fill existing partial matching stacks left-to-right (e.g. 9 -> 15).
        for dst in range.clone() {
            if moving.count == 0 {
                break;
            }
            if let Some(ex) = self.inventory[dst].as_mut()
                && ex.item == moving.item
                && ex.count < max_stack
            {
                let add = moving.count.min(max_stack - ex.count);
                ex.count += add;
                moving.count -= add;
                changed = true;
            }
        }
        // Pass 2: place remainder into the leftmost empty slot.
        let mut remaining = (moving.count > 0).then_some(moving);
        if remaining.is_some() {
            for dst in range {
                if self.inventory[dst].is_none() {
                    self.inventory[dst] = remaining.take();
                    changed = true;
                    break;
                }
            }
        }
        if let Some(left) = remaining {
            self.inventory[slot] = Some(left);
        }
        if changed && self.remote.is_some() {
            self.send_creative_slots();
        }
        changed
    }
    #[cfg(target_os = "android")]
    pub(super) fn android_creative_right_stack(&self, slot: usize) -> Option<ItemStack> {
        match slot {
            0..36 => self.inventory[slot].clone(),
            100..104 => self.craft_grid[slot - 100].clone(),
            200 => self.craft_result(),
            560..564 => self.armor[slot - 560].clone(),
            564 => self.offhand.clone(),
            _ => None,
        }
    }
    #[cfg(target_os = "android")]
    pub(super) fn android_creative_split_begin(&mut self, slot: usize, half: bool) {
        if slot == 200 || !(slot < 36 || (100..104).contains(&slot)) {
            return;
        }
        let Some(base_item) = self.android_creative_right_stack(slot) else {
            return;
        };
        let count = if half {
            base_item.count.div_ceil(2)
        } else {
            base_item.count
        };
        if count == 0 {
            return;
        }
        CREATIVE_SPLIT_BASE.with(|c| c.set(count));
        CREATIVE_SPLIT_ITEM.with(|c| *c.borrow_mut() = Some(base_item));
        CREATIVE_SPLIT_SLOTS.with(|c| {
            let mut v = c.borrow_mut();
            v.clear();
            v.push(slot); // [0] = origin (excluded from QUICK_CRAFT target count)
        });
    }
    #[cfg(target_os = "android")]
    pub(super) fn android_creative_split_cancel(&mut self) {
        CREATIVE_SPLIT_SLOTS.with(|c| c.borrow_mut().clear());
        CREATIVE_SPLIT_ITEM.with(|c| {
            let _ = c.borrow_mut().take();
        });
        CREATIVE_SPLIT_BASE.with(|c| c.set(0));
    }
    #[cfg(target_os = "android")]
    pub(super) fn android_creative_split_add_slot(&mut self, slot: usize) {
        if slot == 200 || !(slot < 36 || (100..104).contains(&slot)) {
            return;
        }
        let Some(base_item) = CREATIVE_SPLIT_ITEM.with(|c| c.borrow().clone()) else {
            return;
        };
        let max_stack = horizon_client::menu::item_max_stack(
            Some(&self.loop_context),
            self.items(),
            &base_item,
        )
        .max(1);
        let compatible = match self.android_creative_right_stack(slot) {
            None => true,
            Some(ex) => ex.item == base_item.item && ex.count < max_stack,
        };
        if !compatible {
            return;
        }
        CREATIVE_SPLIT_SLOTS.with(|c| {
            let mut v = c.borrow_mut();
            if !v.contains(&slot) {
                v.push(slot);
            }
        });
    }
    /// Exact Starling QUICK_CRAFT spread: origin slot (`valid_slots[0]`) is NOT part of the
    /// divisor, so 64 dragged over 6 empty slots gives 10 each with 4 returned to origin (`4,10,10,10,10,10,10`).
    #[cfg(target_os = "android")]
    pub(super) fn android_creative_split_commit(&mut self) -> Vec<(ItemStack, usize, usize)> {
        let mut slides = Vec::new();
        let slots = CREATIVE_SPLIT_SLOTS.with(|c| std::mem::take(&mut *c.borrow_mut()));
        let base_item = CREATIVE_SPLIT_ITEM.with(|c| c.borrow_mut().take());
        let picked_total = CREATIVE_SPLIT_BASE.with(|c| c.replace(0));
        let Some(template) = base_item else {
            return slides;
        };
        if slots.len() <= 1 || picked_total == 0 {
            return slides;
        }
        let origin = slots[0];
        let max_stack = horizon_client::menu::item_max_stack(
            Some(&self.loop_context),
            self.items(),
            &template,
        )
        .max(1);
        let targets: Vec<usize> = slots[1..]
            .iter()
            .copied()
            .filter(|&s| s != origin && s != 200 && (s < 36 || (100..104).contains(&s)))
            .filter(|&s| match self.android_creative_right_stack(s) {
                None => true,
                Some(ex) => ex.item == template.item && ex.count < max_stack,
            })
            .collect();
        if targets.is_empty() {
            return slides;
        }
        let origin_have = self
            .android_creative_right_stack(origin)
            .filter(|s| s.item == template.item)
            .map(|s| s.count)
            .unwrap_or(0);
        let pool = picked_total.min(origin_have);
        if pool == 0 {
            return slides;
        }
        let share = pool / targets.len() as u32;
        if share == 0 {
            return slides;
        }
        let mut taken = 0u32;
        for slot in targets {
            let room = match self.android_creative_right_stack(slot) {
                None => max_stack,
                Some(ex) if ex.item == template.item => max_stack.saturating_sub(ex.count),
                _ => 0,
            };
            let give = share.min(room).min(pool.saturating_sub(taken));
            if give == 0 {
                continue;
            }
            let dst = if (100..104).contains(&slot) {
                &mut self.craft_grid[slot - 100]
            } else {
                &mut self.inventory[slot]
            };
            let slide_count = match dst {
                None => {
                    let mut st = template.clone();
                    st.count = give;
                    *dst = Some(st);
                    give
                }
                Some(ex) => {
                    ex.count += give;
                    ex.count
                }
            };
            let mut sl = template.clone();
            sl.count = slide_count;
            slides.push((sl, origin, slot));
            taken += give;
        }
        if taken > 0 {
            let left = origin_have.saturating_sub(taken);
            let src = if (100..104).contains(&origin) {
                &mut self.craft_grid[origin - 100]
            } else {
                &mut self.inventory[origin]
            };
            if left == 0 {
                *src = None;
            } else if let Some(s) = src.as_mut() {
                s.count = left;
            }
            self.carried = None;
            if self.remote.is_some() {
                self.send_creative_slots();
            }
        }
        slides
    }
    pub(super) fn creative_origin(batch: &HudBatch) -> (f32, f32) {
        let (x, y) = batch.centered_origin(Creative::WIDTH, Creative::HEIGHT);
        #[cfg(target_os = "android")]
        {
            return (x - Self::creative_shift_get(), y);
        }
        #[cfg(not(target_os = "android"))]
        (x, y)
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
        let lines: Vec<_> = text
            .split('\n')
            .map(|line| (horizon_client::text::Text::literal(line), u32::MAX))
            .collect();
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
        #[cfg(target_os = "android")]
        let split_on = self.creative_split_fit(batch.width);
        #[cfg(target_os = "android")]
        CREATIVE_SHIFT.with(|c| c.set(if split_on { Self::creative_split_shift(batch.width) } else { 0.0 }));
        #[cfg(not(target_os = "android"))]
        let split_on = false;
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
        // Split Creative (Starling b262ef.jpg): stretch left catalog to 6 rows of 9 items (hiding duplicate hotbar).
        if split_on && !tab.inventory {
            const ACROSS: f32 = 172.0;
            for (from, to, height) in [(89.0f32, 107.0f32, 18.0f32), (107.0f32, 125.0f32, 4.0f32)] {
                batch.texture_blit_baked(
                    &self.gui.atlas,
                    background,
                    [ox, oy + to, ACROSS, height],
                    [0.0, from],
                    [256.0; 2],
                );
            }
        }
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
            if split_on {
                // Split Creative (Starling b262ef.jpg): 6th catalog row replaces duplicate hotbar on the left window.
                let row_idx = self.creative_screen.first_row(&self.pack.names) + 5;
                let items = self.creative_screen.items(&self.pack.names);
                for c in 0..9 {
                    let (x, y) = (ox + 9.0 + c as f32 * 18.0, oy + 108.0);
                    let over = cursor.0 >= x - 1.0
                        && cursor.0 < x + 17.0
                        && cursor.1 >= y - 1.0
                        && cursor.1 < y + 17.0;
                    if over {
                        self.draw_slot_highlight(batch, false, x, y, Some(("creative", 45 + c as i32)));
                    }
                    if let Some(stack) = items.get(row_idx * 9 + c) {
                        self.draw_item(batch, stack, x, y);
                        if over {
                            hovered = Some((stack.clone(), true));
                        }
                    }
                    if over {
                        self.draw_slot_highlight(batch, true, x, y, Some(("creative", 45 + c as i32)));
                    }
                }
            } else {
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
        #[cfg(target_os = "android")]
        let skip_first_carried = split_on && !tab.inventory;
        #[cfg(not(target_os = "android"))]
        let skip_first_carried = false;
        if !skip_first_carried {
            self.draw_carried(batch);
        }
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
        } else if !split_on
            && let Some((ref item, grid)) = hovered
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
        if !split_on
            && let Some(i) = Creative::hovered_tab(&tabs, self.creative_screen.page, (ox, oy), cursor)
            && let Some(t) = tabs.get(i)
        {
            let title = self.creative_tab_title(t);
            self.tooltip(batch, &title, cursor.0, cursor.1);
        }
        if let Some(tooltip) = browser_tip {
            self.draw_mod_browser_tooltip(batch, tooltip);
        }
        #[cfg(target_os = "android")]
        if split_on && !tab.inventory {
            let (cx_mid, cy_mid) = batch.centered_origin(Creative::WIDTH, Creative::HEIGHT);
            let rx = cx_mid + Self::creative_split_shift(batch.width);
            let ry = cy_mid;

            // Crisp white selection border on the currently selected catalog item (Starling l84687.jpg).
            let sel_slot = CREATIVE_SELECTED_SLOT.with(std::cell::Cell::get);
            let first_row = self.creative_screen.first_row(&self.pack.names);
            if let Some(item_idx) = sel_slot {
                let first_vis = first_row * 9;
                if item_idx >= first_vis && item_idx < first_vis + 54 {
                    let rel = item_idx - first_vis;
                    let sx = ox + 9.0 + (rel % 9) as f32 * 18.0;
                    let sy = oy + 18.0 + (rel / 9) as f32 * 18.0;
                    batch.fill(&self.gui.atlas, sx - 1.0, sy - 1.0, 18.0, 1.0, rgba(255, 255, 255, 255));
                    batch.fill(&self.gui.atlas, sx - 1.0, sy + 16.0, 18.0, 1.0, rgba(255, 255, 255, 255));
                    batch.fill(&self.gui.atlas, sx - 1.0, sy, 1.0, 16.0, rgba(255, 255, 255, 255));
                    batch.fill(&self.gui.atlas, sx + 16.0, sy, 1.0, 16.0, rgba(255, 255, 255, 255));
                }
            }

            // Exact vanilla `tab_inventory` window (195x136) with NO tabs and NO extra custom buttons/text.
            batch.texture_blit_baked(
                &self.gui.atlas,
                "gui/container/creative_inventory/tab_inventory",
                [rx, ry, Creative::WIDTH, Creative::HEIGHT],
                [0.0; 2],
                [256.0; 2],
            );

            // Live 3D Player preview at exact Starling coords: (73,6)..(105,49), scale 20.0, offset 0.0625.
            self.draw_player_preview(
                batch,
                rx + 73.0,
                ry + 6.0,
                rx + 105.0,
                ry + 49.0,
                20.0,
                0.0625,
            );

            // Exact Starling 2x2 crafting grid + result slot drawn with vanilla 1px bevel.
            let craft_coords: [(usize, f32, f32); 5] = [
                (100, 129.0, 5.0),
                (101, 147.0, 5.0),
                (102, 129.0, 23.0),
                (103, 147.0, 23.0),
                (200, 173.0, 14.0),
            ];
            let mut right_tip: Option<ItemStack> = None;
            let over_trash;
            for (slot_id, sx_off, sy_off) in craft_coords {
                let (sx, sy) = (rx + sx_off, ry + sy_off);
                batch.fill(&self.gui.atlas, sx - 1.0, sy - 1.0, 18.0, 18.0, rgba(55, 55, 55, 255));
                batch.fill(&self.gui.atlas, sx, sy, 17.0, 17.0, rgba(255, 255, 255, 255));
                batch.fill(&self.gui.atlas, sx, sy, 16.0, 16.0, rgba(139, 139, 139, 255));
                let over = cursor.0 >= sx - 1.0
                    && cursor.0 < sx + 17.0
                    && cursor.1 >= sy - 1.0
                    && cursor.1 < sy + 17.0;
                if over {
                    self.draw_slot_highlight(batch, false, sx, sy, None);
                }
                let stack_opt = if slot_id == 200 {
                    self.craft_result()
                } else {
                    self.craft_grid[slot_id - 100].clone()
                };
                if let Some(st) = &stack_opt {
                    self.draw_item(batch, st, sx, sy);
                    if over {
                        right_tip = Some(st.clone());
                    }
                }
                if over {
                    self.draw_slot_highlight(batch, true, sx, sy, None);
                }
            }

            // Armor (560..564), Offhand (564), 27 Main Inventory (9..36), and 9 Hotbar (0..9) at exact vanilla positions.
            let armor_icons = [
                "gui/sprites/container/slot/helmet",
                "gui/sprites/container/slot/chestplate",
                "gui/sprites/container/slot/leggings",
                "gui/sprites/container/slot/boots",
            ];
            for slot in Creative::inventory_slots() {
                let Some((dx, dy)) = Creative::inventory_slot_position(slot) else {
                    continue;
                };
                let (sx, sy) = (rx + dx, ry + dy);
                let over = cursor.0 >= sx - 1.0
                    && cursor.0 < sx + 17.0
                    && cursor.1 >= sy - 1.0
                    && cursor.1 < sy + 17.0;
                if over {
                    self.draw_slot_highlight(batch, false, sx, sy, None);
                }
                let stack_opt = match slot {
                    560..564 => self.armor[slot - 560].as_ref(),
                    564 => self.offhand.as_ref(),
                    0..36 => self.inventory[slot].as_ref(),
                    _ => None,
                };
                if let Some(st) = stack_opt {
                    self.draw_item(batch, st, sx, sy);
                    if over {
                        right_tip = Some(st.clone());
                    }
                } else if (560..564).contains(&slot) {
                    batch.sprite(&self.gui.atlas, armor_icons[slot - 560], sx, sy);
                } else if slot == 564 {
                    batch.sprite(&self.gui.atlas, "gui/sprites/container/slot/shield", sx, sy);
                }
                if over {
                    self.draw_slot_highlight(batch, true, sx, sy, None);
                }
            }

            // Exact Destroy Item red X slot at TRASH_POSITION = (173.0, 112.0).
            let (tx, ty) = (rx + Creative::TRASH_POSITION.0, ry + Creative::TRASH_POSITION.1);
            over_trash = cursor.0 >= tx - 1.0
                && cursor.0 < tx + 17.0
                && cursor.1 >= ty - 1.0
                && cursor.1 < ty + 17.0;
            if over_trash {
                self.draw_slot_highlight(batch, false, tx, ty, None);
                self.draw_slot_highlight(batch, true, tx, ty, None);
            }

            // Crisp white 1px selection border + alpha 60 fill on selected right-panel slot (+ 14x2/7x2 green half bar INSIDE top of slot when half).
            let (sel_right, sel_right_half) = self.android_creative_selected_right();
            let white = rgba(255, 255, 255, 255);
            let mut docked_slot_y: Option<f32> = None;
            if let Some(rs) = sel_right
                && let Some((dx, dy)) = Self::creative_right_slot_pos(rs)
            {
                let (sx, sy) = (rx + dx, ry + dy);
                docked_slot_y = Some(sy);
                batch.fill(&self.gui.atlas, sx, sy, 16.0, 16.0, rgba(255, 255, 255, 60));
                batch.fill(&self.gui.atlas, sx - 1.0, sy - 1.0, 18.0, 1.0, white);
                batch.fill(&self.gui.atlas, sx - 1.0, sy + 16.0, 18.0, 1.0, white);
                batch.fill(&self.gui.atlas, sx - 1.0, sy, 1.0, 16.0, white);
                batch.fill(&self.gui.atlas, sx + 16.0, sy, 1.0, 16.0, white);
                if sel_right_half {
                    batch.fill(&self.gui.atlas, sx + 1.0, sy + 1.0, 14.0, 2.0, rgba(60, 60, 60, 255));
                    batch.fill(&self.gui.atlas, sx + 1.0, sy + 1.0, 7.0, 2.0, rgba(85, 255, 85, 255));
                }
            }

            // Live 450ms green hold bar INSIDE top of slot while resting on a right-panel slot.
            if let Some((hs, p)) = self.android_creative_hold_preview()
                && let Some((dx, dy)) = Self::creative_right_slot_pos(hs)
            {
                let (sx, sy) = (rx + dx + 1.0, ry + dy + 1.0);
                batch.fill(&self.gui.atlas, sx, sy, 14.0, 2.0, rgba(60, 60, 60, 255));
                batch.fill(&self.gui.atlas, sx, sy, 14.0 * p, 2.0, rgba(85, 255, 85, 255));
            }

            // Live preview of exact Starling QUICK_CRAFT spread (origin [0] and result 200 excluded from divisor).
            let split_slots = CREATIVE_SPLIT_SLOTS.with(|c| c.borrow().clone());
            let split_base = CREATIVE_SPLIT_BASE.with(std::cell::Cell::get);
            let split_tpl = CREATIVE_SPLIT_ITEM.with(|c| c.borrow().clone());
            if split_slots.len() > 1 && split_base > 0 && let Some(ref tpl) = split_tpl {
                let origin = split_slots[0];
                let max_stack = horizon_client::menu::item_max_stack(
                    Some(&self.loop_context),
                    self.items(),
                    tpl,
                )
                .max(1);
                let targets: Vec<usize> = split_slots[1..]
                    .iter()
                    .copied()
                    .filter(|&s| s != origin && s != 200)
                    .collect();
                if !targets.is_empty() {
                    let origin_have = self
                        .android_creative_right_stack(origin)
                        .filter(|s| s.same_item_same_components(tpl))
                        .map_or(0, |s| s.count);
                    let pool = split_base.min(origin_have);
                    let share = pool / targets.len() as u32;
                    let mut used = 0u32;
                    for slot in targets {
                        let Some((dx, dy)) = Self::creative_right_slot_pos(slot) else {
                            continue;
                        };
                        let (sx, sy) = (rx + dx, ry + dy);
                        batch.fill(&self.gui.atlas, sx, sy, 16.0, 16.0, rgba(255, 255, 255, 60));
                        batch.fill(&self.gui.atlas, sx - 1.0, sy - 1.0, 18.0, 1.0, white);
                        batch.fill(&self.gui.atlas, sx - 1.0, sy + 16.0, 18.0, 1.0, white);
                        batch.fill(&self.gui.atlas, sx - 1.0, sy, 1.0, 16.0, white);
                        batch.fill(&self.gui.atlas, sx + 16.0, sy, 1.0, 16.0, white);
                        if share > 0 {
                            let existing = self
                                .android_creative_right_stack(slot)
                                .filter(|e| e.same_item_same_components(tpl))
                                .map_or(0, |e| e.count);
                            let give = share.min(max_stack.saturating_sub(existing));
                            used += give;
                            let mut preview = tpl.clone();
                            preview.count = (existing + give).min(max_stack);
                            self.draw_item(batch, &preview, sx, sy);
                        }
                    }
                    if let Some((ox_d, oy_d)) = Self::creative_right_slot_pos(origin) {
                        let rem = origin_have.saturating_sub(used);
                        if rem > 0 {
                            let mut rem_st = tpl.clone();
                            rem_st.count = rem;
                            self.draw_item(batch, &rem_st, rx + ox_d, ry + oy_d);
                        }
                    }
                }
            }

            // Ease-out cubic 150ms sliding stack feedback (exact Starling: cover destination slot grey while flying).
            for (st, from, to, ease) in self.android_creative_take_active_slides() {
                if let (Some((ax, ay)), Some((bx, by))) =
                    (Self::creative_right_slot_pos(from), Self::creative_right_slot_pos(to))
                {
                    batch.fill(&self.gui.atlas, rx + bx, ry + by, 16.0, 16.0, rgba(139, 139, 139, 255));
                    let sx = rx + ax + (bx - ax) * ease;
                    let sy = ry + ay + (by - ay) * ease;
                    self.draw_item(batch, &st, sx, sy);
                }
            }

            // Keep carried stack strictly ON TOP of both windows (Starling 1gi667.jpg).
            self.draw_carried(batch);
            // Dock item name (+ blue category tabs) cleanly at far RIGHT outside the right Inventory panel.
            let docked_stack: Option<ItemStack> = if let Some(ref item) = right_tip {
                Some(item.clone())
            } else if let Some(rs) = sel_right {
                self.android_creative_right_stack(rs)
            } else if let Some(item_idx) = sel_slot {
                self.creative_screen.items(&self.pack.names).get(item_idx).cloned()
            } else {
                None
            };
            let docked_name = if over_trash {
                Some(self.translate_with_fallback("inventory.binSlot", "Destroy Item"))
            } else if let Some(ref st) = docked_stack {
                Some(self.stack_hover_name(st))
            } else {
                CREATIVE_SELECTED_NAME.with(|c| c.borrow().clone())
            };
            if let Some(name) = docked_name {
                const GAP: f32 = 8.0;
                let right_edge = rx + Creative::WIDTH;
                let left_edge = ox;
                let room_right = batch.width - right_edge - GAP - 4.0;
                let room_left = left_edge - GAP - 4.0;
                let max_w = room_right.max(room_left).max(60.0);
                let mut tip_lines: Vec<(horizon_client::text::Text, u32)> = Vec::new();
                let mut cur = String::new();
                for word in name.split_whitespace() {
                    let cand = if cur.is_empty() {
                        word.to_owned()
                    } else {
                        format!("{cur} {word}")
                    };
                    if HudBatch::text_width(&self.gui.atlas, &cand) <= max_w || cur.is_empty() {
                        cur = cand;
                    } else {
                        tip_lines.push((
                            horizon_client::text::Text::literal(std::mem::replace(&mut cur, word.to_owned())),
                            u32::MAX,
                        ));
                    }
                }
                if !cur.is_empty() {
                    tip_lines.push((horizon_client::text::Text::literal(cur), u32::MAX));
                }
                if !over_trash
                    && let Some(ref st) = docked_stack
                {
                    let is_grid = sel_right.is_none() && right_tip.is_none();
                    tip_lines.extend(self.creative_tooltip_tabs(st, is_grid));
                }
                let tw = tip_lines
                    .iter()
                    .map(|(t, _)| HudBatch::text_width(&self.gui.atlas, &t.plain()))
                    .fold(0.0_f32, f32::max);
                let base_y = docked_slot_y.unwrap_or(ry + 56.0);
                let (tx, ty) = if tw <= room_right {
                    (right_edge + GAP, base_y + 4.0)
                } else if tw <= room_left {
                    (left_edge - GAP - tw, base_y + 4.0)
                } else {
                    ((rx + (Creative::WIDTH - tw) * 0.5).max(4.0), ry + Creative::HEIGHT + GAP)
                };
                self.draw_tooltip_lines(batch, &tip_lines, tx - 12.0, ty + 12.0);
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
        #[cfg(target_os = "android")]
        let split_on = self.creative_split_fit(batch.width);
        #[cfg(target_os = "android")]
        CREATIVE_SHIFT.with(|c| c.set(if split_on { Self::creative_split_shift(batch.width) } else { 0.0 }));
        #[cfg(not(target_os = "android"))]
        let split_on = false;
        let (ox, oy) = Self::creative_origin(&batch);
        let (cx, cy) = cursor;
        #[cfg(target_os = "android")]
        if split_on && !self.creative_inventory_open() {
            let (cx_mid, cy_mid) = batch.centered_origin(Creative::WIDTH, Creative::HEIGHT);
            let rx = cx_mid + Self::creative_split_shift(batch.width);
            let ry = cy_mid;
            let in_box = |sx: f32, sy: f32, w: f32, h: f32| {
                cx >= sx && cx < sx + w && cy >= sy && cy < sy + h
            };

            // 1. Right panel (`tab_inventory` 195x136): fully interactive!
            if in_box(rx, ry, Creative::WIDTH, Creative::HEIGHT) {
                self.inv_clicks.skip_release();
                // Destroy Item red X at exact TRASH_POSITION = (173.0, 112.0).
                if in_box(rx + Creative::TRASH_POSITION.0 - 1.0, ry + Creative::TRASH_POSITION.1 - 1.0, 18.0, 18.0) {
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
                    if self.remote.is_some() {
                        self.send_creative_slots();
                    }
                    self.audio.play_button_click();
                    return;
                }
                // Interactive 2x2 crafting grid (100..103).
                let craft_in: [(usize, f32, f32); 4] = [
                    (0, 129.0, 5.0),
                    (1, 147.0, 5.0),
                    (2, 129.0, 23.0),
                    (3, 147.0, 23.0),
                ];
                for (ci, dx, dy) in craft_in {
                    if in_box(rx + dx - 1.0, ry + dy - 1.0, 18.0, 18.0) {
                        let carried_max = self.carried.as_ref().map(|c| {
                            horizon_client::menu::item_max_stack(
                                Some(&self.loop_context),
                                self.items(),
                                c,
                            )
                            .max(1)
                        });
                        if right && let Some(c) = self.carried.as_mut() {
                            let max_stack = carried_max.unwrap_or(1);
                            if self.craft_grid[ci].is_none() {
                                let mut one = c.clone();
                                one.count = 1;
                                self.craft_grid[ci] = Some(one);
                                if c.count > 1 { c.count -= 1; } else { self.carried = None; }
                            } else if let Some(slot_s) = self.craft_grid[ci].as_mut()
                                && slot_s.item == c.item
                                && slot_s.count < max_stack
                            {
                                slot_s.count += 1;
                                if c.count > 1 { c.count -= 1; } else { self.carried = None; }
                            } else {
                                std::mem::swap(&mut self.craft_grid[ci], &mut self.carried);
                            }
                        } else {
                            std::mem::swap(&mut self.craft_grid[ci], &mut self.carried);
                        }
                        self.audio.play_button_click();
                        return;
                    }
                }
                // Interactive crafting result slot (200 at (173, 14)).
                if in_box(rx + 172.0, ry + 13.0, 18.0, 18.0) {
                    if let Some(result) = self.craft_result() {
                        let max_stack = horizon_client::menu::item_max_stack(
                            Some(&self.loop_context),
                            self.items(),
                            &result,
                        )
                        .max(1);
                        let can_take = match &self.carried {
                            None => true,
                            Some(c) => c.item == result.item && c.count + result.count <= max_stack,
                        };
                        if can_take {
                            match &mut self.carried {
                                None => self.carried = Some(result),
                                Some(c) => c.count += result.count,
                            }
                            for g in &mut self.craft_grid[..4] {
                                if let Some(st) = g.as_mut() {
                                    if st.count > 1 {
                                        st.count -= 1;
                                    } else {
                                        *g = None;
                                    }
                                }
                            }
                            if self.remote.is_some() {
                                self.send_creative_slots();
                            }
                            self.audio.play_button_click();
                        }
                    }
                    return;
                }
                // Armor (560..564), Offhand (564), 27 Main Inventory (9..36), and 9 Hotbar (0..9).
                for slot in Creative::inventory_slots() {
                    let Some((dx, dy)) = Creative::inventory_slot_position(slot) else {
                        continue;
                    };
                    if !in_box(rx + dx - 1.0, ry + dy - 1.0, 18.0, 18.0) {
                        continue;
                    }
                    if (560..564).contains(&slot)
                        && let Some(ref c) = self.carried
                        && !super::menu_clicks::armor_slot_accepts(self.items(), c, slot)
                    {
                        return;
                    }
                    let carried_max = self.carried.as_ref().map(|c| {
                        horizon_client::menu::item_max_stack(
                            Some(&self.loop_context),
                            self.items(),
                            c,
                        )
                        .max(1)
                    });
                    let before = (slot >= 560).then(|| self.player_equipment());
                    let target = match slot {
                        560..564 => &mut self.armor[slot - 560],
                        564 => &mut self.offhand,
                        0..36 => &mut self.inventory[slot],
                        _ => continue,
                    };
                    if right && let Some(c) = self.carried.as_mut() {
                        let max_stack = carried_max.unwrap_or(1);
                        if target.is_none() {
                            let mut one = c.clone();
                            one.count = 1;
                            *target = Some(one);
                            if c.count > 1 { c.count -= 1; } else { self.carried = None; }
                        } else if let Some(slot_s) = target.as_mut()
                            && slot_s.item == c.item
                            && slot_s.count < max_stack
                        {
                            slot_s.count += 1;
                            if c.count > 1 { c.count -= 1; } else { self.carried = None; }
                        } else {
                            std::mem::swap(target, &mut self.carried);
                        }
                    } else if right && self.carried.is_none() && let Some(st) = target.as_mut() {
                        let half = (st.count + 1) / 2;
                        let mut take = st.clone();
                        take.count = half;
                        if st.count > half {
                            st.count -= half;
                        } else {
                            *target = None;
                        }
                        self.carried = Some(take);
                    } else {
                        std::mem::swap(target, &mut self.carried);
                    }
                    if let Some(before) = before {
                        self.player_equipment_changed(&before);
                        self.apply_equipment();
                    }
                    if self.remote.is_some() {
                        self.send_creative_slots();
                    }
                    return;
                }
                return;
            }

            // 2. Left panel 6th catalog row (replaces duplicate hotbar row).
            if in_box(ox + 8.0, oy + 107.0, 9.0 * 18.0, 18.0) {
                self.inv_clicks.skip_release();
                let col = ((cx - (ox + 9.0)) / 18.0).floor().clamp(0.0, 8.0) as usize;
                let row_idx = self.creative_screen.first_row(&self.pack.names) + 5;
                let items = self.creative_screen.items(&self.pack.names);
                if let Some(picked) = items.get(row_idx * 9 + col) {
                    let max_stack = horizon_client::menu::item_max_stack(
                        Some(&self.loop_context),
                        self.items(),
                        picked,
                    )
                    .max(1);
                    if let Some(c) = self.carried.as_mut() {
                        if c.item == picked.item {
                            if !right && c.count < max_stack {
                                c.count = (c.count + 1).min(max_stack);
                            } else if right {
                                if c.count > 1 { c.count -= 1; } else { self.carried = None; }
                            }
                        } else {
                            self.carried = None;
                        }
                    } else {
                        let mut st = picked.clone();
                        st.count = if !right && self.android_touch_controls.settings.creative_one_tap_stack {
                            max_stack
                        } else {
                            1
                        };
                        self.carried = Some(st);
                    }
                } else if self.carried.is_some() {
                    if right {
                        if let Some(c) = self.carried.as_mut() {
                            if c.count > 1 { c.count -= 1; } else { self.carried = None; }
                        }
                    } else {
                        self.carried = None;
                    }
                }
                return;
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
            self.audio.play_button_click();
            select_creative_tab(&mut self.creative_screen, &mut self.inv_clicks, i);
            self.creative_screen.release();
            #[cfg(target_os = "android")]
            Self::android_creative_clear_selection();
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
