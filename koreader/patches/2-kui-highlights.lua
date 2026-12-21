--[[
KUI highlights, inside KOReader:

- a Tag… button in the highlight menu (after selecting text, or a highlight's "…"): it lists the
  tags already made, this book's first, and New tag…; tapping one adds or removes it. Tags are
  written into the highlight's note as #tag, so KOReader's notes and exports show them and KUI
  reads them. Each tag can have a symbol (from FreeSerif, which KOReader's menus fall back to),
  chosen after New tag… or by holding the tag. The tags and their symbols are shared by every
  book, one "tag symbol" line each in /mnt/us/apps/kui/tags.txt.
- opening at a highlight chosen in KUI: KUI writes the book and the highlight's position to
  /var/tmp/kui_goto before it opens the book.

Installed by kindle-kui's install.sh as koreader/patches/2-kui-highlights.lua.
]]

local ButtonDialog = require("ui/widget/buttondialog")
local Event = require("ui/event")
local InputDialog = require("ui/widget/inputdialog")
local ReaderHighlight = require("apps/reader/modules/readerhighlight")
local ReaderUI = require("apps/reader/readerui")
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
        input_hint = "red flag",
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
    local on = note_tags(item.note)
    local _, sym = load_tags()
    local dialog
    local buttons = {}
    local row = {}
    for _, tag in ipairs(tag_choices(hl.ui)) do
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
        { text = "New tag…", callback = function() UIManager:close(dialog); new_tag(hl, index) end },
        { text = "Done", callback = function() UIManager:close(dialog) end },
    })
    dialog = ButtonDialog:new{ title = "Tag this highlight\n(hold a tag to give it a symbol)", buttons = buttons }
    UIManager:show(dialog)
end

local orig_init = ReaderHighlight.init
ReaderHighlight.init = function(self, ...)
    orig_init(self, ...)
    self:addToHighlightDialog("05_kui_tag", function(this, index)
        return {
            text = "Tag…",
            enabled = index ~= nil or this.hold_pos ~= nil,
            callback = function()
                if index then
                    this:onClose()
                    show_tags(this, index)
                else
                    -- Saved like Add note saves it, then tagged
                    this:showHighlightPrompt(function(new_index)
                        if new_index then show_tags(this, new_index) end
                    end)
                end
            end,
        }
    end)
end

-- Open at the highlight KUI asked for
local Goto = WidgetContainer:extend{ name = "kuigoto" }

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
