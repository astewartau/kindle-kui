--[[
KUI highlights, inside KOReader: highlighting made simple, with tags.

- Hold a word: Highlight or Look up. Hold and drag over a passage: it is highlighted at once.
  Holding for KOReader's long-hold time still gives KOReader's full menu.
- Just after highlighting, and when a highlight is tapped: Tag, Note, and Undo (or Remove), under
  the highlight's note and tags.
  No colours or styles: this screen has neither.
- Tags: chosen from the tags already made (this book's first) or a new one, and written into
  the highlight's note as #tag, so KOReader's notes and exports show them and KUI reads them.
  Each tag can have a symbol (from FreeSerif, which KOReader's menus fall back to), chosen
  when it is made or by holding it. Tags and symbols are shared by every book, one
  "tag symbol" line each in /mnt/us/apps/kui/tags.txt.
- Notes tab → Tags: every tag with its symbol and how many of this book's highlights carry it;
  each can be shown (KOReader's list of highlights, filtered to it), renamed, given a symbol or
  deleted. Renaming and deleting change every book's highlights; deleting keeps the highlights.
- Opening at a highlight chosen in KUI: KUI writes the book and the highlight's position to
  /var/tmp/kui_goto before it opens the book.

Installed by kindle-kui's install.sh as koreader/patches/2-kui-highlights.lua.
]]

local ButtonDialog = require("ui/widget/buttondialog")
local ConfirmBox = require("ui/widget/confirmbox")
local DocSettings = require("docsettings")
local lfs = require("libs/libkoreader-lfs")
local Event = require("ui/event")
local InputDialog = require("ui/widget/inputdialog")
local ReaderHighlight = require("apps/reader/modules/readerhighlight")
local ReaderUI = require("apps/reader/readerui")
local Size = require("ui/size")
local UIManager = require("ui/uimanager")
local WidgetContainer = require("ui/widget/container/widgetcontainer")
local logger = require("logger")

local TAGS = "/mnt/us/apps/kui/tags.txt"
local GOTO = "/var/tmp/kui_goto"

local function read_lines(path)
    local out = {}
    local f = io.open(path, "r")
    if not f then return out end
    for line in f:lines() do
        if line ~= "" then table.insert(out, line) end
    end
    f:close()
    return out
end

-- Symbols KUI and KOReader can both draw
local SYMBOLS = {
    "⚑", "♥", "★", "☠", "⚠", "✿", "☂", "☀", "☾", "⚡", "♪", "✎",
    "☺", "☹", "✝", "⚔", "♛", "☕", "⌛", "⚓", "⚖", "✓", "✗", "❄",
}

-- The saved tags in order, and each one's symbol
local function load_tags()
    local list, sym = {}, {}
    for _, line in ipairs(read_lines(TAGS)) do
        local tag, s = line:match("^(%S+)%s*(.*)$")
        if tag then
            table.insert(list, tag)
            if s ~= "" then sym[tag] = s end
        end
    end
    return list, sym
end

local function save_tags(list, sym)
    local f = io.open(TAGS .. ".tmp", "w")
    if not f then return end
    for _, tag in ipairs(list) do
        f:write(tag, sym[tag] and (" " .. sym[tag]) or "", "\n")
    end
    f:close()
    os.rename(TAGS .. ".tmp", TAGS)
end

local function remember(tag, symbol)
    local list, sym = load_tags()
    local known = false
    for _, t in ipairs(list) do known = known or t == tag end
    if not known then table.insert(list, tag) end
    if symbol ~= nil then sym[tag] = symbol or nil end
    save_tags(list, sym)
end

-- Tags in a note, lower-cased, as KUI reads them
local function note_tags(note)
    local out = {}
    for tag in (note or ""):gmatch("#([%w_%-]+)") do
        out[tag:lower()] = true
    end
    return out
end

local function clean(name)
    return (name or ""):lower():gsub("^#+", ""):gsub("%s+", "-"):gsub("[^%w_%-]", "")
end

-- This book's tags first, most used first, then the rest of the saved list
local function tag_choices(ui)
    local counts, order = {}, {}
    for _, item in ipairs(ui.annotation.annotations) do
        for tag in pairs(note_tags(item.note)) do
            if not counts[tag] then table.insert(order, tag) end
            counts[tag] = (counts[tag] or 0) + 1
        end
    end
    table.sort(order, function(a, b) return counts[a] > counts[b] end)
    local seen = {}
    for _, tag in ipairs(order) do seen[tag] = true end
    for _, tag in ipairs((load_tags())) do
        if not seen[tag] then
            seen[tag] = true
            table.insert(order, tag)
        end
    end
    return order
end

local function set_tag(hl, index, tag, on)
    local item = hl.ui.annotation.annotations[index]
    local had_note = item.note ~= nil
    local note = item.note or ""
    if on then
        note = note == "" and ("#" .. tag) or (note .. " #" .. tag)
    else
        note = note:gsub("%s*#" .. tag:gsub("%-", "%%-") .. "%f[^%w_%-]", "", 1)
        note = note:gsub("^%s+", "")
    end
    item.note = note ~= "" and note or nil
    local change = (item.note and 1 or 0) - (had_note and 1 or 0)
    hl.ui:handleEvent(Event:new("AnnotationsModified", { item, nb_notes_added = change, index_modified = index }))
    UIManager:setDirty(hl.dialog, "ui")
end

local show_tags

local function pick_symbol(hl, index, tag)
    local dialog
    local buttons, row = {}, {}
    for _, s in ipairs(SYMBOLS) do
        table.insert(row, {
            text = s,
            callback = function()
                UIManager:close(dialog)
                remember(tag, s)
                show_tags(hl, index)
            end,
        })
        if #row == 6 then
            table.insert(buttons, row)
            row = {}
        end
    end
    table.insert(buttons, {
        { text = "No symbol", callback = function() UIManager:close(dialog); remember(tag, false); show_tags(hl, index) end },
    })
    dialog = ButtonDialog:new{ title = "Symbol for #" .. tag, buttons = buttons }
    UIManager:show(dialog)
end

local function new_tag(hl, index)
    local input
    input = InputDialog:new{
        title = "New tag",
        buttons = {{
            { text = "Cancel", id = "close", callback = function() UIManager:close(input) end },
            {
                text = "Add",
                is_enter_default = true,
                callback = function()
                    local tag = clean(input:getInputText())
                    UIManager:close(input)
                    if tag == "" then return end
                    remember(tag)
                    if not note_tags(hl.ui.annotation.annotations[index].note)[tag] then
                        set_tag(hl, index, tag, true)
                    end
                    pick_symbol(hl, index, tag)
                end,
            },
        }},
    }
    UIManager:show(input)
    input:onShowKeyboard()
end

show_tags = function(hl, index)
    local item = hl.ui.annotation.annotations[index]
    if not item then return end
    local choices = tag_choices(hl.ui)
    if #choices == 0 then
        new_tag(hl, index)
        return
    end
    local on = note_tags(item.note)
    local _, sym = load_tags()
    local dialog
    local buttons = {}
    local row = {}
    for _, tag in ipairs(choices) do
        table.insert(row, {
            text = (on[tag] and "✓ " or "") .. (sym[tag] and (sym[tag] .. " ") or "") .. "#" .. tag,
            callback = function()
                UIManager:close(dialog)
                set_tag(hl, index, tag, not on[tag])
                show_tags(hl, index)
            end,
            hold_callback = function()
                UIManager:close(dialog)
                pick_symbol(hl, index, tag)
            end,
        })
        if #row == 2 then
            table.insert(buttons, row)
            row = {}
        end
    end
    if #row > 0 then table.insert(buttons, row) end
    table.insert(buttons, {
        { text = "New tag", callback = function() UIManager:close(dialog); new_tag(hl, index) end },
        { text = "Done", callback = function() UIManager:close(dialog) end },
    })
    dialog = ButtonDialog:new{ title = "Tags\n(hold one to give it a symbol)", buttons = buttons }
    UIManager:show(dialog)
end

-- ---------------------------------------------------------------- highlighting

-- Below the text if there is room, else above it, else in the middle
local function anchor(hl, dialog, index)
    local ok, boxes = pcall(function()
        return index and hl:getHighlightVisibleBoxes(index) or (hl.selected_text.sboxes or hl.selected_text.pboxes)
    end)
    if not ok or not boxes or #boxes == 0 then return end
    local box0, box1 = boxes[1], boxes[#boxes]
    if box0.y > box1.y then box0, box1 = box1, box0 end
    if hl.ui.paging then
        local page = index and hl.ui.annotation.annotations[index].pos0.page or hl.selected_text.pos0.page
        box0 = hl.view:pageToScreenTransform(page, box0)
        box1 = hl.view:pageToScreenTransform(page, box1)
        if not (box0 and box1) then return end
    end
    local pad = Size.padding.large
    local h = dialog:getContentSize().h + 2 * pad
    if box1.y + box1.h + h <= hl.screen_h then
        return { y = box1.y + box1.h + pad }, true
    elseif h <= box0.y then
        return { y = box0.y - pad }
    end
end

local function tag_line(note)
    local _, sym = load_tags()
    local out = {}
    for found in (note or ""):gmatch("#([%w_%-]+)") do
        local tag = found:lower()
        table.insert(out, (sym[tag] and (sym[tag] .. " ") or "") .. "#" .. tag)
    end
    return #out > 0 and table.concat(out, "    ") or nil
end

-- What to do with a highlight: just made (Undo) or tapped (Remove)
local function highlight_bar(hl, index, fresh)
    local item = hl.ui.annotation.annotations[index]
    if not item then return end
    -- The note in its own words, then its tags with their symbols
    local words = item.note and item.note:gsub("%s*#[%w_%-]+", ""):gsub("^%s+", "") or ""
    local has_note = words:find("%S") ~= nil
    local title = {}
    if has_note then table.insert(title, words) end
    table.insert(title, tag_line(item.note))
    local dialog
    dialog = ButtonDialog:new{
        title = #title > 0 and table.concat(title, "\n\n") or (fresh and "Highlighted" or nil),
        title_align = "center",
        buttons = {{
            { text = "Tag", callback = function() UIManager:close(dialog); show_tags(hl, index) end },
            { text = has_note and "Edit note" or "Note", callback = function() UIManager:close(dialog); hl:editNote(index, item.note == nil) end },
            {
                text = fresh and "Undo" or "Remove",
                callback = function()
                    UIManager:close(dialog)
                    hl:deleteHighlight(index)
                end,
            },
        }},
        anchor = function() return anchor(hl, dialog, index) end,
    }
    UIManager:show(dialog, "[ui]")
end

local function highlight_now(hl)
    local index = hl:saveHighlight(true)
    hl:clear()
    if index then highlight_bar(hl, index, true) end
end

local function word_choice(hl)
    local dialog
    dialog = ButtonDialog:new{
        buttons = {{
            { text = "Highlight", callback = function() UIManager:close(dialog); highlight_now(hl) end },
            { text = "Look up", callback = function() UIManager:close(dialog); hl:lookupDictWord() end },
        }},
        anchor = function() return anchor(hl, dialog) end,
        tap_close_callback = function() hl:clear() end,
    }
    hl.highlight_dialog = dialog
    UIManager:show(dialog, "[ui]")
end

-- A single word asks; KOReader's own long hold still gets its full menu
local orig_release = ReaderHighlight.onHoldRelease
ReaderHighlight.onHoldRelease = function(self, ...)
    self.kui_long_hold = self.long_hold_reached
    if self.is_word_selection and not self.select_mode and not self.clear_id and not self.long_hold_reached then
        self.is_word_selection = false
    end
    return orig_release(self, ...)
end

local orig_menu = ReaderHighlight.onShowHighlightMenu
ReaderHighlight.onShowHighlightMenu = function(self, index)
    local long = self.kui_long_hold
    self.kui_long_hold = false
    if index or long or not self.selected_text then
        return orig_menu(self, index)
    end
    local text = (self.selected_text.text or ""):gsub("^%s+", ""):gsub("%s+$", "")
    if text ~= "" and not text:find("%s") then
        word_choice(self)
    else
        highlight_now(self)
    end
    return true
end

-- Tapping a highlight, with a note or without, gives the same bar (KOReader would show a note
-- on its own, and read one starting with # as Markdown)
ReaderHighlight.showHighlightDialog = function(self, index)
    highlight_bar(self, index, false)
    return true
end
ReaderHighlight.showHighlightNoteOrDialog = ReaderHighlight.showHighlightDialog

-- ---------------------------------------------------------------- managing tags

local DOCS = "/mnt/us/documents"

-- A note with #from renamed to #to, or taken out when to is nil; nil when nothing is left
local function retag(note, from, to)
    local pat = "(%s*)#" .. from:gsub("%-", "%%-") .. "%f[^%w_%-]"
    local out = note:gsub(pat, function(sp) return to and (sp .. "#" .. to) or "" end):gsub("^%s+", "")
    return out ~= "" and out or nil
end

-- Every other book's sidecar: fn(annotations) returns how many it changed
local function each_other_book(skip, fn)
    local changed = 0
    local function walk(dir)
        for name in lfs.dir(dir) do
            if name ~= "." and name ~= ".." then
                local path = dir .. "/" .. name
                if lfs.attributes(path, "mode") == "directory" then
                    local ext
                    if name:match("%.sdr$") then
                        for f in lfs.dir(path) do
                            ext = ext or f:match("^metadata%.(%w+)%.lua$")
                        end
                    end
                    if ext then
                        local doc = path:sub(1, -5) .. "." .. ext
                        if doc ~= skip then
                            local ds = DocSettings:open(doc)
                            local list = ds:readSetting("annotations")
                            local n = list and fn(list) or 0
                            if n > 0 then
                                ds:saveSetting("annotations", list)
                                ds:flush()
                                changed = changed + n
                            end
                        end
                    else
                        walk(path)
                    end
                end
            end
        end
    end
    pcall(walk, DOCS)
    return changed
end

-- Rename a tag (or delete it, to = nil) on every highlight in every book; returns how many changed
local function retag_everywhere(ui, from, to, dry_run)
    local function apply(list, live)
        local n = 0
        for i, item in ipairs(list) do
            if item.note and note_tags(item.note)[from] then
                n = n + 1
                if not dry_run then
                    local had = item.note ~= nil
                    item.note = retag(item.note, from, to)
                    if live then
                        local change = (item.note and 1 or 0) - (had and 1 or 0)
                        ui:handleEvent(Event:new("AnnotationsModified", { item, nb_notes_added = change, index_modified = i }))
                    end
                end
            end
        end
        return n
    end
    local here = apply(ui.annotation.annotations, true)
    return here + each_other_book(ui.document.file, function(list) return apply(list, false) end)
end

local manage_tags

local function rename_tag(ui, tag)
    local input
    input = InputDialog:new{
        title = "Rename #" .. tag,
        input = tag,
        buttons = {{
            { text = "Cancel", id = "close", callback = function() UIManager:close(input); manage_tags(ui) end },
            {
                text = "Rename",
                is_enter_default = true,
                callback = function()
                    local to = clean(input:getInputText())
                    UIManager:close(input)
                    if to ~= "" and to ~= tag then
                        local list, sym = load_tags()
                        for i, t in ipairs(list) do
                            if t == to then table.remove(list, i) break end
                        end
                        for i, t in ipairs(list) do
                            if t == tag then list[i] = to end
                        end
                        sym[to], sym[tag] = sym[to] or sym[tag], nil
                        save_tags(list, sym)
                        retag_everywhere(ui, tag, to)
                    end
                    manage_tags(ui)
                end,
            },
        }},
    }
    UIManager:show(input)
    input:onShowKeyboard()
end

local function delete_tag(ui, tag)
    local n = retag_everywhere(ui, tag, nil, true)
    UIManager:show(ConfirmBox:new{
        text = n > 0 and ("Delete #" .. tag .. "?\n\nIt comes off " .. n .. (n == 1 and " highlight" or " highlights") .. ". The highlights stay.")
            or ("Delete #" .. tag .. "?"),
        ok_text = "Delete",
        ok_callback = function()
            retag_everywhere(ui, tag, nil)
            local list, sym = load_tags()
            for i, t in ipairs(list) do
                if t == tag then table.remove(list, i) break end
            end
            sym[tag] = nil
            save_tags(list, sym)
            manage_tags(ui)
        end,
        cancel_callback = function() manage_tags(ui) end,
    })
end

local function symbol_for(ui, tag)
    local dialog
    local buttons, row = {}, {}
    for _, s in ipairs(SYMBOLS) do
        table.insert(row, { text = s, callback = function() UIManager:close(dialog); remember(tag, s); manage_tags(ui) end })
        if #row == 6 then
            table.insert(buttons, row)
            row = {}
        end
    end
    table.insert(buttons, { { text = "No symbol", callback = function() UIManager:close(dialog); remember(tag, false); manage_tags(ui) end } })
    dialog = ButtonDialog:new{ title = "Symbol for #" .. tag, buttons = buttons }
    UIManager:show(dialog)
end

local function new_tag_only(ui)
    local input
    input = InputDialog:new{
        title = "New tag",
        buttons = {{
            { text = "Cancel", id = "close", callback = function() UIManager:close(input); manage_tags(ui) end },
            {
                text = "Add",
                is_enter_default = true,
                callback = function()
                    local tag = clean(input:getInputText())
                    UIManager:close(input)
                    if tag == "" then return manage_tags(ui) end
                    remember(tag)
                    symbol_for(ui, tag)
                end,
            },
        }},
    }
    UIManager:show(input)
    input:onShowKeyboard()
end

local function tag_actions(ui, tag)
    local _, sym = load_tags()
    local dialog
    dialog = ButtonDialog:new{
        title = (sym[tag] and (sym[tag] .. " ") or "") .. "#" .. tag,
        title_align = "center",
        buttons = {
            {
                {
                    text = "Show highlights",
                    callback = function()
                        UIManager:close(dialog)
                        local bm = ui.bookmark
                        bm.match_table = { search_str = "#" .. tag, highlight = true, note = true }
                        bm:onShowBookmark()
                    end,
                },
            },
            {
                { text = "Rename", callback = function() UIManager:close(dialog); rename_tag(ui, tag) end },
                { text = "Symbol", callback = function() UIManager:close(dialog); symbol_for(ui, tag) end },
                { text = "Delete", callback = function() UIManager:close(dialog); delete_tag(ui, tag) end },
            },
            { { text = "Back", callback = function() UIManager:close(dialog); manage_tags(ui) end } },
        },
    }
    UIManager:show(dialog)
end

manage_tags = function(ui)
    local counts = {}
    for _, item in ipairs(ui.annotation.annotations) do
        for tag in pairs(note_tags(item.note)) do counts[tag] = (counts[tag] or 0) + 1 end
    end
    local _, sym = load_tags()
    local dialog
    local buttons = {}
    for _, tag in ipairs(tag_choices(ui)) do
        local n = counts[tag]
        table.insert(buttons, {{
            text = (sym[tag] and (sym[tag] .. "  ") or "") .. "#" .. tag .. (n and ("   ·   " .. n .. " here") or ""),
            align = "left",
            callback = function() UIManager:close(dialog); tag_actions(ui, tag) end,
        }})
    end
    table.insert(buttons, {
        { text = "New tag", callback = function() UIManager:close(dialog); new_tag_only(ui) end },
        { text = "Close", callback = function() UIManager:close(dialog) end },
    })
    dialog = ButtonDialog:new{
        title = #buttons > 1 and "Tags" or "Tags\n\nNo tags yet. Make one here, or with Tag after highlighting.",
        buttons = buttons,
    }
    UIManager:show(dialog)
end

-- Open at the highlight KUI asked for; the Tags item in the menu
local Goto = WidgetContainer:extend{ name = "kuigoto" }

function Goto:init()
    self.ui.menu:registerToMainMenu(self)
end

function Goto:addToMainMenu(menu_items)
    menu_items.kui_tags = {
        text = "Tags",
        callback = function(touchmenu_instance)
            if touchmenu_instance then touchmenu_instance:closeMenu() end
            manage_tags(self.ui)
        end,
    }
end

function Goto:onReaderReady()
    local lines = read_lines(GOTO)
    os.remove(GOTO)
    if lines[1] ~= self.ui.document.file or not lines[2] then return end
    local target = self.ui.paging and tonumber(lines[2]) or lines[2]
    UIManager:nextTick(function()
        local ok, err = pcall(function() self.ui.bookmark:gotoBookmark(target, target) end)
        if not ok then logger.warn("KUI highlights: could not open at the highlight:", err) end
    end)
end

local orig_ui_init = ReaderUI.init
ReaderUI.init = function(self, ...)
    orig_ui_init(self, ...)
    local ok, err = pcall(function() self:registerModule("kuigoto", Goto:new{ ui = self }) end)
    if not ok then logger.warn("KUI highlights: no opening at highlights,", err) end
end

logger.info("KUI highlights: on")
