Set fso = CreateObject("Scripting.FileSystemObject")
Set sh = CreateObject("WScript.Shell")
dir = fso.GetParentFolderName(WScript.ScriptFullName)
sh.CurrentDirectory = dir
exe = Chr(34) & dir & "\velopwl-server.exe" & Chr(34) & " --open"
sh.Run exe, 0, False
