--[[
KUI reading mode: KOReader is only for reading. KUI opens books and owns the library,
Wi-Fi, sleep screen and the rest, so this patch:

- keeps a back-to-KUI arrow and six tabs (Contents, Notes, Aa, Look up, Display, Book), plus
  Listen when KinAMP's kinamp.koplugin is installed, with
  Material icons from <koreader>/icons/kui.*.svg, and drops every other item,
  including the file browser, history, favorites and collections;
- returns to KUI wherever KOReader would show its file browser (closing a book,
  the Home gesture, a file that fails to open);
- ignores gestures that would open history, favorites, collections or another file;
- replaces the end-of-book prompt with Mark as finished / Back to KUI / Stay;
- turns off the library, download and sync plugins.

Create /mnt/us/KOREADER_FULL (or <koreader>/KOREADER_FULL elsewhere) and restart
KOReader to get the full KOReader back.

Installed by kindle-kui's install.sh as koreader/patches/2-kui-reading-mode.lua
("2-" runs once the UI is ready, before the book opens).
]]

local lfs = require("libs/libkoreader-lfs")
local logger = require("logger")

for _, flag in ipairs({ "/mnt/us/KOREADER_FULL", "./KOREADER_FULL" }) do
    if lfs.attributes(flag, "mode") then
        logger.info("KUI reading mode: off (" .. flag .. " exists)")
        return
    end
end

local Event = require("ui/event")
local UIManager = require("ui/uimanager")
local _ = require("gettext")

-- The reader menu. Tab and item ids are KOReader's (frontend/ui/elements/reader_menu_order.lua);
-- anything not reachable from here is removed rather than shown under "NEW:".
local ORDER = {
    ["KOMenu:menu_buttons"] = { "kui_home", "navi", "kui_notes", "typeset", "search", "kui_listen", "setting", "main" },
    -- A tab with no submenu still needs an entry, or MenuSorter drops it (KOReader's own
    -- file browser tab is listed as filemanager = {} for the same reason)
    kui_home = {},
    -- Opens KinAMP's player (kinamp.koplugin); only present when that plugin is installed
    kui_listen = {},
    -- Where am I
    navi = {
        "table_of_contents",
        "----------------------------",
        "book_map",
        "page_browser",
        "----------------------------",
        "go_to",
        "skim_to",
        "----------------------------",
        "go_to_previous_location",
        "go_to_next_location",
    },
    -- What have I marked ("bookmarks" is KOReader's list of bookmarks, highlights and notes)
    kui_notes = {
        "bookmarks",
        "bookmark_search",
        "kui_tags",
        "----------------------------",
        "highlight_options",
        "exporter",
    },
    -- How does the text look
    typeset = {
        "change_font",
        "typography",
        "style_tweaks",
        "----------------------------",
        "switch_zoom_mode",
        "page_overlap",
    },
    -- What does this mean, where is it
    search = {
        "fulltext_search",
        "fulltext_search_findall_results",
        "----------------------------",
        "dictionary_lookup",
        "dictionary_lookup_history",
        "vocabbuilder",
        "----------------------------",
        "dictionary_settings",
    },
    -- How the screen looks and responds
    setting = {
        "frontlight",
        "night_mode",
        "----------------------------",
        "status_bar",
        "screen",
        "taps_and_gestures",
    },
    -- This book, and the way home
    main = {
        "book_status",
        "book_info",
        "----------------------------",
        "read_timer",
        "----------------------------",
        "kui_back",
    },
}

-- Tab icons, installed to <koreader>/icons/ from kindle-kui's koreader/icons/
-- (Material Design Icons, Apache 2.0). Names are our own, so KOREADER_FULL keeps KOReader's.
local TAB_ICONS = {
    navi = "kui.contents",
    kui_notes = "kui.notes",
    typeset = "kui.text",
    search = "kui.lookup",
    setting = "kui.light",
    main = "kui.book",
    kui_home = "kui.back",
    kui_listen = "kui.listen",
}

-- Plugins for finding, fetching or syncing books, and others KUI replaces.
-- statistics stays: KUI's time left and Your reading sheet read its database.
local DISABLED_PLUGINS = {
    "archiveviewer", "batterystat", "bookshortcuts", "calibre", "cloudstorage",
    "coverbrowser", "coverimage", "hello", "httpinspector", "keepalive", "kosync",
    "movetoarchive", "newsdownloader", "opds", "projecttitle", "qrclipboard", "SSH",
    "systemstat", "terminal", "texteditor", "timesync", "wallabag",
}

local function back_to_kui()
    UIManager:broadcastEvent(Event:new("Exit"))
end

-- Menu: add our items, keep only what ORDER reaches, ignore any user menu-order file
local MenuSorter = require("ui/menusorter")
local orig_merge = MenuSorter.mergeAndSort
MenuSorter.mergeAndSort = function(self, config_prefix, item_table, order)
    if config_prefix ~= "reader" then
        return orig_merge(self, config_prefix, item_table, order)
    end
    item_table.kui_notes = { icon = "appbar.navigation" }
    if item_table.kinamp then
        item_table.kui_listen = {
            icon = "appbar.menu",
            remember = false,
            callback = function()
                local ReaderUI = require("apps/reader/readerui")
                if ReaderUI.instance and ReaderUI.instance.menu then
                    ReaderUI.instance.menu:onTapCloseMenu()
                end
                UIManager:broadcastEvent(Event:new("ShowKinAMPPlayer"))
            end,
        }
    end
    item_table.kui_home = {
        icon = "home",
        remember = false,
        callback = function()
            local ReaderUI = require("apps/reader/readerui")
            if ReaderUI.instance and ReaderUI.instance.menu then
                ReaderUI.instance.menu:onTapCloseMenu()
            end
            back_to_kui()
        end,
    }
    local icons_dir = require("datastorage"):getDataDir() .. "/icons/"
    for id, icon in pairs(TAB_ICONS) do
        if item_table[id] and lfs.attributes(icons_dir .. icon .. ".svg", "mode") then
            item_table[id].icon = icon
        end
    end
    item_table.kui_back = {
        text = _("Back to KUI"),
        callback = back_to_kui,
    }
    -- Copy, so KOReader's cached default order keeps its submenus for anything else using it
    local merged = {}
    for k, v in pairs(order) do merged[k] = v end
    for k, v in pairs(ORDER) do merged[k] = v end
    local keep = {}
    local function walk(id)
        if keep[id] then return end
        keep[id] = true
        for _, child in ipairs(merged[id] or {}) do walk(child) end
    end
    walk("KOMenu:menu_buttons")
    for id in pairs(item_table) do
        if not keep[id] then item_table[id] = nil end
    end
    -- Drop order entries for removed submenus too, or MenuSorter logs "menu id not found"
    for id in pairs(merged) do
        if not keep[id] then merged[id] = nil end
    end
    return self:sort(item_table, merged)
end

-- Wherever KOReader would show its file browser, the reader has closed: return to KUI
local ReaderUI = require("apps/reader/readerui")
ReaderUI.showFileManager = function()
    UIManager:quit()
end
ReaderUI.onOpenLastDoc = function() return true end

-- Gestures and keys that would open other books or lists of them
local function swallow() return true end
local FileManagerHistory = require("apps/filemanager/filemanagerhistory")
FileManagerHistory.onShowHist = swallow
FileManagerHistory.onSearchHistory = swallow
local FileManagerCollection = require("apps/filemanager/filemanagercollection")
FileManagerCollection.onShowColl = swallow
FileManagerCollection.onShowCollList = swallow
FileManagerCollection.onShowCollectionsSearchDialog = swallow

-- End of the book: finish, go home, or stay; never the next file or the file browser
local ReaderStatus = require("apps/reader/modules/readerstatus")
ReaderStatus.onOpenNextOrPreviousFileInFolder = swallow
ReaderStatus.onEndOfBook = function(self)
    local ButtonDialog = require("ui/widget/buttondialog")
    if (UIManager:getTopmostVisibleWidget() or {}).name == "end_document" then
        return true
    end
    local dialog
    local finished = (self.ui.doc_settings:readSetting("summary") or {}).status == "complete"
    dialog = ButtonDialog:new{
        name = "end_document",
        title = _("You've reached the end."),
        title_align = "center",
        buttons = {
            {
                {
                    text = finished and _("Finished · back to KUI") or _("Mark as finished · back to KUI"),
                    callback = function()
                        UIManager:close(dialog)
                        if not finished then self:markBook(true) end
                        back_to_kui()
                    end,
                },
            },
            {
                {
                    text = _("Back to KUI"),
                    callback = function()
                        UIManager:close(dialog)
                        back_to_kui()
                    end,
                },
                {
                    text = _("Stay here"),
                    callback = function()
                        UIManager:close(dialog)
                    end,
                },
            },
        },
    }
    UIManager:show(dialog)
    return true
end

-- Plugins: treat ours as disabled for this session only; KOReader's saved list is untouched
local PluginLoader = require("pluginloader")
local orig_discover = PluginLoader._discover
PluginLoader._discover = function(self, ...)
    local saved = G_reader_settings:readSetting("plugins_disabled")
    local merged = {}
    for k, v in pairs(saved or {}) do merged[k] = v end
    for _, name in ipairs(DISABLED_PLUGINS) do merged[name] = true end
    G_reader_settings.data.plugins_disabled = merged
    local ok, result = pcall(orig_discover, self, ...)
    G_reader_settings.data.plugins_disabled = saved
    if not ok then error(result) end
    return result
end

logger.info("KUI reading mode: on")
