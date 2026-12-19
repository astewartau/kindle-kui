--[[
KUI daily goal, inside KOReader:

- a thin line down the left edge of the page that fills from the bottom as today's reading
  approaches the goal set in KUI, with one short note when it gets there;
- minutes of listening in KinAMP while a book is open, for KUI's daily totals;
- how much of the chapter is left when a book closes, for KUI's home screen.

KUI writes today's total and the goal to /var/tmp/kui_today before it opens a book. Without
that file there is no line. Off with the rest of reading mode while KOREADER_FULL exists.

Installed by kindle-kui's install.sh as koreader/patches/2-kui-goal.lua.
]]

local lfs = require("libs/libkoreader-lfs")

for _, flag in ipairs({ "/mnt/us/KOREADER_FULL", "./KOREADER_FULL" }) do
    if lfs.attributes(flag, "mode") then return end
end

local Blitbuffer = require("ffi/blitbuffer")
local Notification = require("ui/widget/notification")
local ReaderUI = require("apps/reader/readerui")
local UIManager = require("ui/uimanager")
local WidgetContainer = require("ui/widget/container/widgetcontainer")
local logger = require("logger")

local TODAY = "/var/tmp/kui_today"
local CHAPTER = "/mnt/us/apps/kui/chapter.txt"
local LISTENING = "/mnt/us/apps/kui/listening.tsv"
local PLAYER_STATUS = "/tmp/kinamp_status"

-- KOReader's own limits for timing a page
local MIN_PAGE, MAX_PAGE = 5, 120
local LINE_W = 4

local function read_file(path)
    local f = io.open(path, "r")
    if not f then return end
    local text = f:read("*a")
    f:close()
    return text
end

-- Whole or not at all: KUI may read the file at any moment
local function write_file(path, text)
    local f = io.open(path .. ".tmp", "w")
    if not f then return end
    f:write(text)
    f:close()
    os.rename(path .. ".tmp", path)
end

local Goal = WidgetContainer:extend{
    name = "kuigoal",
}

function Goal:init()
    local text = read_file(TODAY) or ""
    local day, secs, goal = text:match("^(%S+)\n(%d+)\n(%d+)")
    self.day = os.date("%Y-%m-%d")
    self.goal = tonumber(goal)
    self.secs = day == self.day and tonumber(secs) or 0
    self.page_at = os.time()
    self.tick = function()
        self:listenMinute()
        UIManager:scheduleIn(60, self.tick)
    end
    UIManager:scheduleIn(60, self.tick)
end

function Goal:add(secs)
    local today = os.date("%Y-%m-%d")
    if today ~= self.day then
        self.day, self.secs = today, 0
    end
    local before = self.secs
    self.secs = before + secs
    if self.goal and before < self.goal and self.secs >= self.goal then
        local mins = math.floor(self.goal / 60)
        UIManager:nextTick(function()
            UIManager:show(Notification:new{ text = mins .. " minutes today: goal reached", timeout = 4 })
        end)
    end
end

function Goal:onPageUpdate(pageno)
    if not pageno or pageno == self.page then return end
    local now = os.time()
    local spent = now - self.page_at
    if self.page and spent >= MIN_PAGE then
        self:add(math.min(spent, MAX_PAGE))
    end
    self.page, self.page_at = pageno, now
end

function Goal:listenMinute()
    if not (read_file(PLAYER_STATUS) or ""):find("state=playing", 1, true) then return end
    local alone = os.time() - self.page_at > MAX_PAGE
    local today = os.date("%Y-%m-%d")
    local lines, found = {}, false
    for line in (read_file(LISTENING) or ""):gmatch("[^\n]+") do
        local day, mins, by_itself = line:match("^(%S+)\t(%d+)\t(%d+)")
        if day == today then
            found = true
            line = ("%s\t%d\t%d"):format(day, mins + 1, by_itself + (alone and 1 or 0))
        end
        table.insert(lines, line)
    end
    if not found then
        table.insert(lines, ("%s\t1\t%d"):format(today, alone and 1 or 0))
    end
    write_file(LISTENING, table.concat(lines, "\n") .. "\n")
    if alone then self:add(60) end
end

function Goal:paintTo(bb, x, y)
    if not self.goal or self.goal <= 0 or self.secs <= 0 then return end
    local h = bb:getHeight()
    local fill = math.floor(h * math.min(self.secs / self.goal, 1))
    bb:paintRect(x, y + h - fill, LINE_W, fill, Blitbuffer.COLOR_DARK_GRAY)
end

function Goal:onSuspend()
    UIManager:unschedule(self.tick)
end

function Goal:onResume()
    self.page_at = os.time()
    UIManager:unschedule(self.tick)
    UIManager:scheduleIn(60, self.tick)
end

-- Where the chapter ends and how long that should take, at this book's pace
function Goal:writeChapter()
    local ui = self.ui
    local page = ui:getCurrentPage()
    local pace = ui.statistics and ui.statistics.avg_time
    local title = ui.toc:getTocTitleByPage(page)
    if not (page and pace and pace > 0 and title and title ~= "") then
        os.remove(CHAPTER)
        return
    end
    local stop = ui.toc:getNextChapter(page) or ui.document:getPageCount() + 1
    title = title:gsub("%s+", " ")
    write_file(CHAPTER, ("%s\n%s\n%d\n"):format(ui.document.file, title, math.ceil((stop - page) * pace)))
end

function Goal:onCloseDocument()
    UIManager:unschedule(self.tick)
    local ok, err = pcall(self.writeChapter, self)
    if not ok then logger.warn("KUI goal: chapter not saved:", err) end
end

local orig_init = ReaderUI.init
ReaderUI.init = function(self, ...)
    orig_init(self, ...)
    local ok, err = pcall(function()
        local goal = Goal:new{ ui = self }
        self:registerModule("kuigoal", goal)
        self.view:registerViewModule("kuigoal", goal)
    end)
    if not ok then logger.warn("KUI goal: off,", err) end
end

logger.info("KUI daily goal: on")
