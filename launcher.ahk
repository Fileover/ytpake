#Requires AutoHotkey v2.0
#SingleInstance Force

; ytpake extension updater and launcher (AutoHotkey v2).
; Place next to YouTube.exe. Settings and extension sources are stored in
; launcher-config.ini next to this script. Extension folders are named by
; extension ID by default so unpacked extension IDs stay stable across updates.

global INI_PATH := A_ScriptDir "\launcher-config.ini"
global EXT_DIR := A_ScriptDir "\extensions"

class LauncherApp {
    static Rows := []
    static LV := ""
    static StatusCtrl := ""
    static ProfEdit := ""
    static AutoLaunchCb := ""
    static GuiObj := ""

    static Run(args) {
        if args.Length >= 2 && args[1] = "/selftest" {
            RunSelfTest(args[2])
            return
        }
        EnsureDefaultConfig()
        MigrateLegacyDefaultIds()
        for arg in args {
            switch arg {
                case "/auto", "--update-and-launch":
                    RunCliUpdate(true)
                    return
                case "/update-only", "--update":
                    RunCliUpdate(false)
                    return
            }
        }
        this.ShowGui()
    }

    static ShowGui() {
        g := Gui("-MinimizeBox", "ytpake Extension Updater")
        this.GuiObj := g
        g.MarginX := 12
        g.MarginY := 12
        g.SetFont("s10", "Segoe UI")

        g.AddText("w640", "Extensions in .\extensions beside YouTube.exe (updates close running app instances).")
        LV := g.AddListView("w640 h260 Checked", ["Extension", "Installed", "Source ID / URL", "Status"])
        this.LV := LV
        LV.OnEvent("DoubleClick", (*) => this.UpdateSelected())

        this.RefreshList()
        LV.ModifyCol(1, 200)
        LV.ModifyCol(2, 80)
        LV.ModifyCol(3, 240)
        LV.ModifyCol(4, 115)

        btnY := 322
        b1 := g.AddButton("x12 y" btnY " w150 h30 Default", "Update Checked && Launch")
        b1.OnEvent("Click", (*) => this.OnUpdateAndLaunch())
        b2 := g.AddButton("x+8 w130 h30", "Update Checked")
        b2.OnEvent("Click", (*) => this.UpdateChecked())
        b3 := g.AddButton("x+8 w130 h30", "Update Selected")
        b3.OnEvent("Click", (*) => this.UpdateSelected())

        b4 := g.AddButton("x12 y+10 w100 h30", "Add...")
        b4.OnEvent("Click", (*) => this.AddDialog())
        b5 := g.AddButton("x+8 w130 h30", "Uninstall")
        b5.OnEvent("Click", (*) => this.UninstallSelected())
        b6 := g.AddButton("x+8 w150 h30", "Open extensions folder")
        b6.OnEvent("Click", (*) => OpenExtensionsFolder())
        b7 := g.AddButton("x+8 w120 h30", "Launch YouTube")
        b7.OnEvent("Click", (*) => this.LaunchApp())

        g.AddText("x12 y+14", "Profile # (1-99):")
        this.ProfEdit := g.AddEdit("x+8 w60 Number", IniRead(INI_PATH, "settings", "profile", "1"))
        this.AutoLaunchCb := g.AddCheckBox("x+14 Checked", "Launch YouTube after update")

        this.StatusCtrl := g.AddText("x12 y+12 w640 h34", "Ready. Checked extensions are updated together.")
        g.OnEvent("Close", (*) => ExitApp(0))
        g.Show()
    }

    static RefreshList() {
        LV := this.LV
        LV.Delete()
        this.Rows := []
        for section in ReadSections(INI_PATH) {
            if section = "settings"
                continue
            name := IniRead(INI_PATH, section, "name", section)
            enabled := IniRead(INI_PATH, section, "enabled", "1") = "1"
            folder := EntryFolder(section, INI_PATH)
            manifestPath := EXT_DIR "\" folder "\manifest.json"
            ver := ReadManifestVersion(manifestPath)
            ; Upgrade generic placeholder names from the installed manifest.
            if IsGenericExtName(name, section) {
                manifestName := ReadManifestName(manifestPath)
                if manifestName != "" {
                    name := manifestName
                    IniWrite(name, INI_PATH, section, "name")
                }
            }
            url := IniRead(INI_PATH, section, "url", "")
            src := url != "" ? url : section
            status := ver != "" ? "Installed" : "Not installed"
            LV.Add(enabled ? "Check" : "", name, ver != "" ? ver : "-", src, status)
            this.Rows.Push(section)
        }
    }

    static SetStatus(text) {
        this.StatusCtrl.Value := text
    }

    static SelectedRows() {
        rows := []
        LV := this.LV
        sel := 0
        while (sel := LV.GetNext(sel)) {
            rows.Push(sel)
        }
        return rows
    }

    static CheckedRows() {
        rows := []
        LV := this.LV
        sel := 0
        while (sel := LV.GetNext(sel, "Checked")) {
            rows.Push(sel)
        }
        return rows
    }

    static SaveCheckedToIni() {
        checkedSet := Map()
        for r in this.CheckedRows()
            checkedSet[r] := true
        for idx, section in this.Rows {
            IniWrite(checkedSet.Has(idx) ? "1" : "0", INI_PATH, section, "enabled")
        }
    }

    static UpdateChecked() {
        this.SaveCheckedToIni()
        this.UpdateRows(this.CheckedRows())
    }

    static UpdateSelected() {
        this.SaveCheckedToIni()
        rows := this.SelectedRows()
        if rows.Length = 0
            rows := this.CheckedRows()
        this.UpdateRows(rows)
    }

    static UpdateRows(rows) {
        if rows.Length = 0 {
            MsgBox("Select or check at least one extension.", "ytpake Updater", "Iconi")
            return
        }
        exePath := A_ScriptDir "\YouTube.exe"
        this.SetStatus("Closing running YouTube.exe instances from this folder...")
        CloseProcessesByPath(exePath)

        okCount := 0
        failMsgs := []
        for row in rows {
            section := this.Rows[row]
            name := IniRead(INI_PATH, section, "name", section)
            this.SetStatus("Updating " name "...")
            try {
                entry := ReadEntry(INI_PATH, section)
                newVer := InstallEntry(entry, EXT_DIR)
                okCount += 1
            } catch as err {
                failMsgs.Push(name ": " err.Message)
            }
        }
        this.RefreshList()
        this.SetStatus("Updated " okCount " of " rows.Length " extension(s).")
        if failMsgs.Length > 0
            MsgBox("Some updates failed:`n`n" Join(failMsgs, "`n"), "ytpake Updater", "Icon!")
    }

    static OnUpdateAndLaunch() {
        this.SaveCheckedToIni()
        rows := this.CheckedRows()
        if rows.Length > 0
            this.UpdateRows(rows)
        if this.AutoLaunchCb.Value
            this.LaunchApp()
    }

    static LaunchApp() {
        exePath := A_ScriptDir "\YouTube.exe"
        if !FileExist(exePath) {
            MsgBox("YouTube.exe was not found next to the launcher:`n" exePath, "ytpake Launcher", "Icon!")
            return
        }
        prof := Trim(this.ProfEdit.Value)
        if !IsInteger(prof) || Integer(prof) < 1 || Integer(prof) > 99
            prof := 1
        IniWrite(String(prof), INI_PATH, "settings", "profile")
        args := Integer(prof) != 1 ? " --profile" prof : ""
        Run('"' exePath '"' args, A_ScriptDir)
    }

    static AddDialog() {
        dlg := Gui("-MinimizeBox", "Add extension")
        dlg.MarginX := 14
        dlg.AddText("w480", "Chrome Web Store link / 32-char ID, or direct .zip/.crx URL:")
        urlEdit := dlg.AddEdit("w366 h25", "")
        bDetect := dlg.AddButton("x+6 yp w108 h25", "Detect name")
        bDetect.OnEvent("Click", (*) => detectName())
        dlg.AddText("x14 y+10 w480", "Display name (leave blank to resolve automatically):")
        nameEdit := dlg.AddEdit("w480", "")
        info := dlg.AddText("w480 c606060", "Name is fetched from the Chrome Web Store page, or from the package manifest.")
        installNowCb := dlg.AddCheckBox("x14 y+8 w460 Checked", "Download and install immediately (uses manifest name)")
        ok := dlg.AddButton("x14 y+12 w100 h30 Default", "Add")
        cancel := dlg.AddButton("x+8 w100 h30", "Cancel")
        ok.OnEvent("Click", (*) => submit())
        cancel.OnEvent("Click", (*) => dlg.Destroy())
        dlg.Show()
        return dlg

        detectName() {
            raw := Trim(urlEdit.Value)
            if raw = "" {
                info.Value := "Paste a Chrome Web Store link, ID or package URL first."
                return
            }
            info.Value := "Reading extension manifest..."
            BusyCursor(true)
            found := ""
            try {
                found := ResolveInputName(raw)
            } finally {
                BusyCursor(false)
            }
            if found != "" {
                nameEdit.Value := found
                info.Value := "Resolved name. Click Add to save."
            } else {
                info.Value := "Could not read the name; you can type one manually."
            }
        }

        submit() {
            raw := Trim(urlEdit.Value)
            label := Trim(nameEdit.Value)
            if raw = "" {
                MsgBox("Enter an extension URL or ID.", "Add extension", "Icon!")
                return
            }
            info.Value := "Saving and installing..."
            BusyCursor(true)
            errMsg := ""
            section := ""
            try {
                section := LauncherApp.AddFromInput(raw, label, !installNowCb.Value)
                if section = "" {
                    errMsg := "Not a valid Chrome Web Store ID/URL (or invalid folder name)."
                } else if installNowCb.Value {
                    LauncherApp.InstallOneSection(section)
                    foundName := ReadManifestName(EXT_DIR "\" EntryFolder(section, INI_PATH) "\manifest.json")
                    if foundName != ""
                        IniWrite(foundName, INI_PATH, section, "name")
                }
            } catch as err {
                errMsg := err.Message
            } finally {
                LauncherApp.RefreshList()
                BusyCursor(false)
            }
            if errMsg != "" {
                info.Value := "Failed: " errMsg
            } else {
                dlg.Destroy()
            }
        }
    }

    static AddFromInput(raw, label, resolveNetwork := true) {
        raw := Trim(raw)
        label := Trim(label)
        storeId := ExtractStoreId(raw)
        if storeId != "" {
            section := storeId
            if label = "" {
                existing := IniRead(INI_PATH, section, "name", "")
                if !IsGenericExtName(existing, section) {
                    label := existing
                } else {
                    folder := EntryFolder(section, INI_PATH)
                    label := ReadManifestName(EXT_DIR "\" folder "\manifest.json")
                    if label = "" && resolveNetwork
                        label := ResolveStoreName(storeId)
                    if label = ""
                        label := section
                }
            }
            IniWrite(label, INI_PATH, section, "name")
            IniWrite("1", INI_PATH, section, "enabled")
            IniWrite("", INI_PATH, section, "url")
        } else if InStr(raw, "://") {
            if label = "" && resolveNetwork
                label := ResolvePackageName(raw)
            slug := SanitizeFolder(label != "" ? label : ExtractSlugFromUrl(raw))
            if slug = "" || InStr(slug, "..")
                return false
            if label = ""
                label := slug
            section := slug
            IniWrite(label, INI_PATH, section, "name")
            IniWrite("1", INI_PATH, section, "enabled")
            IniWrite(raw, INI_PATH, section, "url")
            IniWrite(slug, INI_PATH, section, "folder")
        } else {
            return ""
        }
        this.RefreshList()
        return section
    }

    static InstallOneSection(section) {
        CloseProcessesByPath(A_ScriptDir "\YouTube.exe")
        entry := ReadEntry(INI_PATH, section)
        InstallEntry(entry, EXT_DIR)
    }

    static UninstallSelected() {
        rows := this.SelectedRows()
        if rows.Length = 0 {
            MsgBox("Select one or more extensions to uninstall.", "Uninstall extensions", "Iconi")
            return
        }
        targets := []
        for r in rows {
            section := this.Rows[r]
            targets.Push({
                section: section,
                name: IniRead(INI_PATH, section, "name", section),
                folder: EntryFolder(section, INI_PATH)
            })
        }
        msg := "Uninstall " targets.Length " selected extension(s)?`n`nThis deletes their folders from extensions\ and removes them from the launcher list."
        if MsgBox(msg, "Uninstall extensions", "YesNo Icon?") != "Yes"
            return
        result := UninstallSections(targets)
        this.RefreshList()
        this.SetStatus("Uninstalled " result.removed " extension(s). Deleted " result.deletedFolders " folder(s).")
        if result.failedDirs.Length > 0 {
            MsgBox("Entries were removed from the list, but some folders could not be fully deleted (check permissions or files in use):`n`n" . Join(result.failedDirs, "`n"), "Uninstall extensions", "Icon!")
        }
    }
}

UninstallSections(targets) {
    ; Stop running instances of this folder's app so extension files are unlocked.
    CloseProcessesByPath(A_ScriptDir "\YouTube.exe")

    removed := 0
    deletedFolders := 0
    failedDirs := []
    for t in targets {
        IniDelete(INI_PATH, t.section)
        removed += 1

        folderName := t.folder != "" ? t.folder : t.section
        folderName := SanitizeFolder(folderName)
        if folderName = "" || InStr(folderName, "..")
            continue
        dirPath := EXT_DIR "\" folderName
        if !DirExist(dirPath)
            continue
        try {
            DirDelete(dirPath, true)
        }
        if DirExist(dirPath) {
            Sleep 400
            try DirDelete(dirPath, true)
        }
        if DirExist(dirPath)
            failedDirs.Push(dirPath)
        else
            deletedFolders += 1
    }
    return { removed: removed, deletedFolders: deletedFolders, failedDirs: failedDirs }
}

IsGenericExtName(name, section) {
    return name = "" || name = section || RegExMatch(name, "i)^Extension [a-p]{32}$")
}

CleanSingleLine(text) {
    return Trim(RegExReplace(text, "\s+", " "))
}

ReadManifestName(manifestPath) {
    if !FileExist(manifestPath)
        return ""
    try {
        dir := RegExReplace(manifestPath, "[\\/][^\\/]+$", "")
        text := FileRead(manifestPath, "UTF-8")
        raw := ""
        if RegExMatch(text, '"name"\s*:\s*"([^"]+)"', &m)
            raw := m[1]
        else if RegExMatch(text, '"short_name"\s*:\s*"([^"]+)"', &m)
            raw := m[1]

        if RegExMatch(raw, "^__MSG_([A-Za-z0-9_@]+)__$", &mk) {
            key := mk[1]
            resolved := LookupLocaleMessage(dir, text, key)
            if resolved != ""
                raw := resolved
        }
        raw := StrReplace(raw, '\"', '"')
        raw := StrReplace(raw, "\\", "\")
        return CleanSingleLine(raw)
    } catch {
        return ""
    }
}

LookupLocaleMessage(extDir, manifestText, key) {
    locales := []
    if RegExMatch(manifestText, '"default_locale"\s*:\s*"([^"]+)"', &m)
        locales.Push(m[1])
    if !InArray(locales, "en")
        locales.Push("en")
    loop files extDir "\_locales\*", "D" {
        loc := A_LoopFileName
        if !InArray(locales, loc)
            locales.Push(loc)
        break
    }

    keyEsc := RegExReplace(key, '([\\.+*?()|^\[\]{}])', "\$1")
    pattern := '"' keyEsc '"\s*:\s*\{[^{}]{0,600}?"message"\s*:\s*"([^"]+)"'
    for loc in locales {
        msgFile := extDir "\_locales\" loc "\messages.json"
        if !FileExist(msgFile)
            continue
        try {
            content := FileRead(msgFile, "UTF-8")
            if RegExMatch(content, pattern, &m)
                return StrReplace(m[1], '\"', '"')
        } catch {
            continue
        }
    }
    return ""
}

InArray(arr, value) {
    for item in arr
        if item = value
            return true
    return false
}

ResolveStoreName(storeId) {
    ; Read the name from the package manifest (page HTML is client-rendered).
    return ResolvePackageName(BuildStoreCrxUrl(storeId))
}

ResolveInputName(raw) {
    raw := Trim(raw)
    storeId := ExtractStoreId(raw)
    if storeId != ""
        return ResolveStoreName(storeId)
    if InStr(raw, "://")
        return ResolvePackageName(raw)
    return ""
}

ResolvePackageName(pkgUrl) {
    tmp := A_Temp "\ytpake-name-" ScriptPid() "-" Random(10000, 99999)
    DirCreate(tmp)
    try {
        pkgFile := tmp "\pkg.bin"
        DownloadToFile(pkgUrl, pkgFile)
        zipFile := tmp "\pkg.zip"
        if IsCrxFile(pkgFile)
            StripCrxToZip(pkgFile, zipFile)
        else
            FileCopy(pkgFile, zipFile, 1)
        unpacked := tmp "\unpacked"
        ExtractZip(zipFile, unpacked)
        root := FindExtensionRoot(unpacked)
        return ReadManifestName(root "\manifest.json")
    } catch {
        return ""
    } finally {
        if DirExist(tmp) {
            try DirDelete(tmp, true)
        }
    }
}

EntryFolder(section, iniPath) {
    folder := IniRead(iniPath, section, "folder", "")
    return folder != "" ? folder : section
}

ReadSections(iniPath) {
    raw := IniRead(iniPath)
    list := []
    loop parse raw, "`n", "`r" {
        s := Trim(A_LoopField)
        if s != ""
            list.Push(s)
    }
    return list
}

ReadEntry(iniPath, section) {
    return {
        id: section,
        name: IniRead(iniPath, section, "name", section),
        url: IniRead(iniPath, section, "url", ""),
        folder: IniRead(iniPath, section, "folder", "")
    }
}

EnsureDefaultConfig() {
    if FileExist(INI_PATH)
        return
    IniWrite("1", INI_PATH, "settings", "profile")
    AddDefaultSection("ddkjiahejlhfcafbddmgiahcphecmpfh", "uBlock Origin Lite", 1)
    AddDefaultSection("mnjggcdmjocbbbhaepdhchncahnbgone", "SponsorBlock", 1)
    AddDefaultSection("gebbhagfogifgggkldgodflihgfeippi", "Return YouTube Dislike", 0)
    AddDefaultSection("ponfpcnoihfmfllpaingbgckeeldkhle", "Enhancer for YouTube", 0)
}

AddDefaultSection(id, name, enabled) {
    IniWrite(name, INI_PATH, id, "name")
    IniWrite(enabled ? "1" : "0", INI_PATH, id, "enabled")
}

MigrateLegacyDefaultIds() {
    oldId := "geabhigceadfljbdbedfnpmhpgcihpnh"
    newId := "gebbhagfogifgggkldgodflihgfeippi"
    if IniRead(INI_PATH, oldId, "name", "") = ""
        return
    enabled := IniRead(INI_PATH, oldId, "enabled", "0")
    customUrl := IniRead(INI_PATH, oldId, "url", "")
    IniDelete(INI_PATH, oldId)
    if IniRead(INI_PATH, newId, "name", "") = "" {
        IniWrite("Return YouTube Dislike", INI_PATH, newId, "name")
        IniWrite(enabled, INI_PATH, newId, "enabled")
        IniWrite(customUrl, INI_PATH, newId, "url")
    }
}

ExtractStoreId(raw) {
    raw := Trim(raw)
    if RegExMatch(raw, "^[a-p]{32}$")
        return StrLower(raw)
    if RegExMatch(raw, "i)chromewebstore\.google\.com\/detail\/(?:[^\/]*\/)?([a-p]{32})", &m)
        return StrLower(m[1])
    if RegExMatch(raw, "i)chrome\.google\.com\/webstore\/detail\/(?:[^\/]*\/)?([a-p]{32})", &m)
        return StrLower(m[1])
    return ""
}

ExtractSlugFromUrl(url) {
    clean := RegExReplace(url, "[?#].*$", "")
    name := RegExReplace(clean, ".*\/")
    return RegExReplace(name, "i)\.(zip|crx)$", "")
}

SanitizeFolder(name) {
    name := RegExReplace(name, '[\\/:*?"<>|]', "-")
    name := RegExReplace(name, "\s+", "-")
    name := RegExReplace(name, "^[.-]+|[.-]+$", "")
    if name = ""
        return ""
    return SubStr(name, 1, 60)
}

BuildStoreCrxUrl(id) {
    return "https://clients2.google.com/service/update2/crx?response=redirect&prodversion=130.0.0.0&acceptformat=crx3&x=id%3D"
        . id "%26uc"
}

IsCrxFile(path) {
    try {
        f := FileOpen(path, "r")
        if !IsObject(f) || f.Length < 16 {
            if IsObject(f)
                f.Close()
            return false
        }
        magic := f.ReadUInt()
        f.Close()
        return magic = 0x34327243 ; "Cr24"
    } catch {
        return false
    }
}

DownloadToFile(url, destPath) {
    ; Bundled Windows curl.exe via WScript.Exec (keeps GUI message pump responsive).
    curlExe := A_WinDir "\System32\curl.exe"
    if !FileExist(curlExe)
        throw Error("Bundled curl.exe not found at " curlExe)
    ua := "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36"
    maxSec := 180
    cmd := '"' curlExe '" -fL -sS --retry 2 --connect-timeout 15 --max-time ' maxSec ' -A "' ua '" -o "' destPath '" "' url '"'
    shell := ComObject("WScript.Shell")
    ex := shell.Exec(cmd)
    started := A_TickCount
    while (ex.Status = 0) { ; 0 = WshRunning
        if (A_TickCount - started > (maxSec + 30) * 1000) {
            try ex.Terminate()
            throw Error("Download timed out")
        }
        Sleep 100
    }
    errText := ""
    try errText := Trim(ex.StdErr.ReadAll())
    if ex.ExitCode != 0
        throw Error("Download failed (exit " ex.ExitCode ")" (errText != "" ? ": " errText : ""))
    if !FileExist(destPath) || FileGetSize(destPath) < 1024
        throw Error("Downloaded file missing or too small")
    return true
}

RunHidden(cmdLine) {
    shell := ComObject("WScript.Shell")
    return shell.Run(cmdLine, 0, true)
}

StripCrxToZip(crxPath, zipPath) {
    f := FileOpen(crxPath, "r")
    size := f.Length
    if size < 20 {
        f.Close()
        throw Error("CRX file too small")
    }
    buf := Buffer(size)
    f.RawRead(buf, size)
    f.Close()

    magic := NumGet(buf, 0, "UInt")
    ver := NumGet(buf, 4, "UInt")
    if magic != 0x34327243 || (ver != 2 && ver != 3)
        throw Error("Not a valid CRX package")

    zipStart := 0
    if ver = 3 {
        zipStart := 12 + NumGet(buf, 8, "UInt")
    } else {
        zipStart := 16 + NumGet(buf, 8, "UInt") + NumGet(buf, 12, "UInt")
    }
    if zipStart >= size || NumGet(buf, zipStart, "UShort") != 0x4B50
        throw Error("ZIP header not found inside CRX")

    zipLen := size - zipStart
    out := Buffer(zipLen)
    DllCall("RtlMoveMemory", "Ptr", out.Ptr, "Ptr", buf.Ptr + zipStart, "UPtr", zipLen)
    zf := FileOpen(zipPath, "w")
    zf.RawWrite(out, zipLen)
    zf.Close()
}

ExtractZip(zipPath, outDir) {
    DirCreate(outDir)
    sevenZ := ""
    for candidate in ["C:\Program Files\7-Zip\7z.exe", "C:\Program Files (x86)\7-Zip\7z.exe"] {
        if FileExist(candidate) {
            sevenZ := candidate
            break
        }
    }
    if sevenZ != "" {
        rc := RunHidden('"' sevenZ '" x -y -o"' outDir '" "' zipPath '"')
        if rc = 0
            return
    }
    ps := A_WinDir "\System32\WindowsPowerShell\v1.0\powershell.exe"
    args := "-NoProfile -NonInteractive -ExecutionPolicy Bypass -Command Expand-Archive -LiteralPath '" StrReplace(zipPath, "'", "''") "' -DestinationPath '" StrReplace(outDir, "'", "''") "' -Force"
    rc := RunHidden('"' ps '" ' args)
    if rc != 0
        throw Error("Unzip failed with exit code " rc)
}

FindExtensionRoot(extractDir) {
    if FileExist(extractDir "\manifest.json")
        return extractDir
    found := ""
    loop files extractDir "\*", "D" {
        sub := A_LoopFileFullPath
        if FileExist(sub "\manifest.json") {
            found := sub
            break
        }
    }
    if found != ""
        return found
    throw Error("manifest.json not found in extracted package")
}

ReadManifestVersion(manifestPath) {
    if !FileExist(manifestPath)
        return ""
    try {
        text := FileRead(manifestPath, "UTF-8")
        if RegExMatch(text, '"version"\s*:\s*"([^"]+)"', &m)
            return m[1]
    } catch {
        return ""
    }
    return ""
}

InstallEntry(entry, extensionsDir) {
    folder := entry.folder != "" ? entry.folder : entry.id
    folder := SanitizeFolder(folder)
    if folder = "" || InStr(folder, "..")
        throw Error("Invalid destination folder name")

    DirCreate(extensionsDir)
    stamp := ScriptPid() "-" Random(10000, 99999)
    staging := extensionsDir "\.staging-" folder "-" stamp
    backup := extensionsDir "\.backup-" folder "-" stamp
    DirCreate(unpacked := staging "\unpacked")

    target := extensionsDir "\" folder
    movedOld := false
    try {
        pkgUrl := entry.url != "" ? entry.url : BuildStoreCrxUrl(entry.id)
        pkgFile := staging "\pkg.bin"
        DownloadToFile(pkgUrl, pkgFile)

        zipFile := staging "\pkg.zip"
        if IsCrxFile(pkgFile)
            StripCrxToZip(pkgFile, zipFile)
        else
            FileCopy(pkgFile, zipFile, 1)

        ExtractZip(zipFile, unpacked)
        srcRoot := FindExtensionRoot(unpacked)

        if DirExist(target) {
            DirMove(target, backup)
            movedOld := true
        }
        DirMove(srcRoot, target)
        if movedOld && DirExist(backup)
            DirDelete(backup, true)
        if DirExist(staging)
            DirDelete(staging, true)
        ver := ReadManifestVersion(target "\manifest.json")
        return ver != "" ? ver : "installed"
    } catch as err {
        if movedOld && DirExist(backup) && !DirExist(target)
            DirMove(backup, target)
        if DirExist(staging) {
            try DirDelete(staging, true)
        }
        throw err
    }
}

CloseProcessesByPath(exePath) {
    local targetLower := StrLower(exePath)
    pids := []
    try {
        wmi := ComObject("winmgmts:")
        query := wmi.ExecQuery("SELECT ProcessId, ExecutablePath FROM Win32_Process WHERE Name = 'YouTube.exe'")
        for proc in query {
            ep := proc.ExecutablePath
            if ep != "" && StrLower(ep) = targetLower
                pids.Push(proc.ProcessId)
        }
    } catch {
        return
    }

    for pid in pids {
        wins := WinGetList("ahk_pid " pid)
        for hwnd in wins
            PostMessage(0x0010, 0, 0, , "ahk_id " hwnd) ; WM_CLOSE
    }
    deadline := A_TickCount + 8000
    while A_TickCount < deadline {
        anyAlive := false
        for pid in pids {
            if ProcessExist(pid)
                anyAlive := true
        }
        if !anyAlive
            return
        Sleep 200
    }
    for pid in pids {
        if ProcessExist(pid) {
            try ProcessClose(pid)
        }
    }
    Sleep 300
}

OpenExtensionsFolder() {
    DirCreate(EXT_DIR)
    Run(EXT_DIR)
}

RunCliUpdate(alsoLaunch) {
    EnsureDefaultConfig()
    MigrateLegacyDefaultIds()
    ini := INI_PATH
    entries := []
    for section in ReadSections(ini) {
        if section = "settings"
            continue
        if IniRead(ini, section, "enabled", "1") = "1"
            entries.Push(ReadEntry(ini, section))
    }
    if entries.Length > 0
        CloseProcessesByPath(A_ScriptDir "\YouTube.exe")

    results := []
    okCount := 0
    for entry in entries {
        try {
            ver := InstallEntry(entry, EXT_DIR)
            okCount += 1
            results.Push(entry.name ": OK " ver)
        } catch as err {
            results.Push(entry.name ": FAIL " err.Message)
        }
    }
    logPath := A_ScriptDir "\launcher-update.log"
    try {
        FileAppend(FormatTime(, "yyyy-MM-dd HH:mm:ss") " updated " okCount "/" entries.Length "`n" Join(results, "`n") "`n", logPath, "UTF-8")
    }

    if alsoLaunch {
        prof := IniRead(ini, "settings", "profile", "1")
        exePath := A_ScriptDir "\YouTube.exe"
        args := Integer(prof) != 1 ? " --profile" prof : ""
        if FileExist(exePath)
            Run('"' exePath '"' args, A_ScriptDir)
    }
    ExitApp(okCount = entries.Length ? 0 : 1)
}

RunSelfTest(resultPath) {
    try {
        base := A_Temp "\ytpake-launcher-selftest-" ScriptPid()
        if DirExist(base)
            DirDelete(base, true)
        extRoot := base "\extensions"
        DirCreate(extRoot)

        id := "mnjggcdmjocbbbhaepdhchncahnbgone"
        entry := { id: id, name: "SponsorBlock", url: "", folder: "" }
        ver1 := InstallEntry(entry, extRoot)
        target := extRoot "\" id
        if !FileExist(target "\manifest.json")
            throw Error("manifest missing after first install")
        if ReadManifestVersion(target "\manifest.json") != ver1
            throw Error("version mismatch after first install")

        ; Second run exercises the replace-and-backup swap path.
        ver2 := InstallEntry(entry, extRoot)
        if ver2 != ver1
            throw Error("second install version differs: " ver1 " vs " ver2)

        leftovers := 0
        loop files extRoot "\.*", "D" {
            leftovers += 1
        }
        if leftovers > 0
            throw Error("staging or backup folders were not cleaned up")

        FileAppend("PASS version=" ver2 " path=" target "`n", resultPath, "UTF-8")
        try DirDelete(base, true)
        ExitApp(0)
    } catch as err {
        try FileAppend("FAIL " err.Message " at line " err.Line "`n", resultPath, "UTF-8")
        ExitApp(1)
    }
}

ScriptPid() {
    return DllCall("GetCurrentProcessId", "UInt")
}

BusyCursor(busy) {
    id := busy ? 32514 : 32512 ; IDC_WAIT or IDC_ARROW
    h := DllCall("LoadCursor", "Ptr", 0, "Ptr", id, "Ptr")
    DllCall("SetCursor", "Ptr", h, "Ptr")
}

Join(arr, sep) {
    out := ""
    for item in arr
        out .= (out = "" ? "" : sep) item
    return out
}

LauncherApp.Run(A_Args)
