; Vimora installer for Windows (NSIS 3) — builds on Linux too (`makensis`), no Windows needed.
;
; Two programs, one installer: the teacher program and the student program. Everything goes into
; one folder, C:\Program Files (x86)\Vimora (fixed, no folder page).
;
; Interactive: the installer starts Vimora's own small setup window (`vimora-student.exe
; setup-wizard`): language (with flags) -> teacher or student -> it runs this installer again
; silently and shows the progress. If that window can't open, the plain pages below are used.
;
; Silent (Vimora's updates and the setup window use these):
;   student:  setup.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /TYPE=student /COMPONENTS=agent
;   teacher:  setup.exe /SILENT /SUPPRESSMSGBOXES /NORESTART /TYPE=teacher /COMPONENTS=teacher
;   also:     /LANG=ru|en  (program language; legacy uz is accepted as en)   /LAUNCH
; Old spellings stay accepted: /COMPONENTS=console (teacher), /COMPONENTS=agent (student).
;
; Up to 0.3.27 Vimora lived in C:\Program Files\Vimora (vimora-client.exe / vimora-server.exe).
; Such a computer is moved here — except a frozen student computer (UWF / Shadow Defender): it
; is updated in place, because a move would be thrown away at its next restart. The student
; service moves it once the freeze is off.
;
; A student computer's Vimora can only be removed by the teacher (uninstall.exe /BYTEACHER).
;
; Build:  makensis -DVERSION=0.3.28 -DBINDIR=target/x86_64-pc-windows-gnu/release installer/windows/vimora.nsi

!ifndef VERSION
  !define VERSION "0.0.0"
!endif
!ifndef BINDIR
  !define BINDIR "..\..\target\release"
!endif
!ifndef OUTFILE
  !define OUTFILE "..\..\dist\Classroom-PC-manager-${VERSION}-windows-x64-setup.exe"
!endif

Unicode true
Name "Classroom PC manager"
OutFile "${OUTFILE}"
InstallDir "$PROGRAMFILES32\Vimora"
RequestExecutionLevel admin
SetCompressor /SOLID lzma
BrandingText "Classroom PC manager ${VERSION}"
ShowInstDetails nevershow
ShowUninstDetails nevershow

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Classroom PC manager"
VIAddVersionKey "FileDescription" "Classroom PC manager setup"
VIAddVersionKey "CompanyName" "VEYMAY"
VIAddVersionKey "LegalCopyright" "(c) 2026 VEYMAY"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"

!include "MUI2.nsh"
!include "nsDialogs.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"
!include "x64.nsh"

!define MUI_ICON "..\..\assets\brand\vimora-installer.ico"
!define MUI_UNICON "..\..\assets\brand\vimora-installer.ico"
!define MUI_ABORTWARNING

!define RUNKEY "Software\Microsoft\Windows\CurrentVersion\Run"
!define UNKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Vimora"
!define LEGACY "$PROGRAMFILES64\Vimora"

; The step the installer is at, written for Vimora's service (it shows it to the teacher and
; can tell a stuck installer from a slow one): %ProgramData%\Vimora\updates\install-step.txt.
!macro Step name
  ReadEnvStr $R8 ProgramData
  CreateDirectory "$R8\Vimora\updates"
  FileOpen $R9 "$R8\Vimora\updates\install-step.txt" w
  FileWrite $R9 "${name}"
  FileClose $R9
!macroend

Var Role        ; "student" | "teacher"
Var Silent
Var Lang        ; "ru" | "en" | "" (legacy "uz" is normalized to "en")
Var Launch
Var ExeName     ; the student program's file name (old name when updated in place)
Var InPlace
Var ByTeacher
Var RadioStudent
Var RadioTeacher

; --- pages (only when Vimora's own setup window could not open) -------------------------------
Page custom RolePage RolePageLeave
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "Russian"

LangString RoleTitle ${LANG_RUSSIAN} "Classroom PC manager"
LangString RoleTitle ${LANG_ENGLISH} "Classroom PC manager"
LangString RoleSub ${LANG_RUSSIAN} "Какую программу установить?"
LangString RoleSub ${LANG_ENGLISH} "Which program?"
LangString TypeStudent ${LANG_RUSSIAN} "Ученик — компьютер в классе"
LangString TypeStudent ${LANG_ENGLISH} "Student — a classroom computer"
LangString TypeTeacher ${LANG_RUSSIAN} "Учитель — управление классом"
LangString TypeTeacher ${LANG_ENGLISH} "Teacher — runs the classroom"
LangString UnTeacherOnly ${LANG_RUSSIAN} "Удалить Classroom PC manager может только учитель."
LangString UnTeacherOnly ${LANG_ENGLISH} "Only the teacher can remove Classroom PC manager."
LangString UnFrozen ${LANG_RUSSIAN} "Компьютер заморожен. Заморозка отключена: после перезагрузки Classroom PC manager удалится автоматически."
LangString UnFrozen ${LANG_ENGLISH} "This computer is frozen. The freeze is off now: Classroom PC manager removes itself after the restart."

; --- start-up: command line, then Vimora's own setup window ------------------------------------
Function .onInit
  StrCpy $Role "student"
  StrCpy $Silent "0"
  StrCpy $Lang ""
  StrCpy $Launch "0"
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/TYPE=" $R1
  ${IfNot} ${Errors}
    ${If} $R1 == "teacher"
      StrCpy $Role "teacher"
    ${EndIf}
  ${EndIf}
  ClearErrors
  ${GetOptions} $R0 "/COMPONENTS=" $R1
  ${IfNot} ${Errors}
    ${If} $R1 == "teacher"
    ${OrIf} $R1 == "console"
      StrCpy $Role "teacher"
    ${ElseIf} $R1 == "student"
    ${OrIf} $R1 == "agent"
      StrCpy $Role "student"
    ${EndIf}
  ${EndIf}
  ClearErrors
  ${GetOptions} $R0 "/LANG=" $R1
  ${IfNot} ${Errors}
    ; Keep old update commands working, but never save or present Uzbek.
    ${If} $R1 == "ru"
      StrCpy $Lang "ru"
    ${Else}
      StrCpy $Lang "en"
    ${EndIf}
  ${EndIf}
  ClearErrors
  ${GetOptions} $R0 "/LAUNCH" $R1
  ${IfNot} ${Errors}
    StrCpy $Launch "1"
  ${EndIf}
  ClearErrors
  ${GetOptions} $R0 "/VERYSILENT" $R1
  ${IfNot} ${Errors}
    StrCpy $Silent "1"
  ${EndIf}
  ClearErrors
  ${GetOptions} $R0 "/SILENT" $R1
  ${IfNot} ${Errors}
    StrCpy $Silent "1"
  ${EndIf}
  ${If} ${Silent}
    StrCpy $Silent "1"
  ${EndIf}
  ${If} $Lang == "ru"
    StrCpy $LANGUAGE ${LANG_RUSSIAN}
  ${ElseIf} $Lang == "en"
    StrCpy $LANGUAGE ${LANG_ENGLISH}
  ${EndIf}
  ${If} ${RunningX64}
    SetRegView 64
    ${DisableX64FSRedirection}
  ${EndIf}
  ; The student program also serves as the setup window and the freeze check.
  InitPluginsDir
  SetOutPath "$PLUGINSDIR"
  File "${BINDIR}\vimora-student.exe"
  ${If} $Silent == "1"
    SetSilent silent
  ${Else}
    ; 0 = installed, 1 = closed: done. Anything else (no window possible): the pages below.
    ExecWait '"$PLUGINSDIR\vimora-student.exe" setup-wizard "$EXEPATH"' $0
    ${If} $0 == 0
    ${OrIf} $0 == 1
      Quit
    ${EndIf}
  ${EndIf}
FunctionEnd

Function RolePage
  ${If} $Silent == "1"
    Abort
  ${EndIf}
  !insertmacro MUI_HEADER_TEXT "$(RoleTitle)" "$(RoleSub)"
  nsDialogs::Create 1018
  Pop $0
  ${NSD_CreateRadioButton} 10u 18u 280u 14u "$(TypeStudent)"
  Pop $RadioStudent
  ${NSD_CreateRadioButton} 10u 40u 280u 14u "$(TypeTeacher)"
  Pop $RadioTeacher
  ${If} $Role == "teacher"
    ${NSD_Check} $RadioTeacher
  ${Else}
    ${NSD_Check} $RadioStudent
  ${EndIf}
  nsDialogs::Show
FunctionEnd

Function RolePageLeave
  ${NSD_GetState} $RadioTeacher $0
  ${If} $0 == ${BST_CHECKED}
    StrCpy $Role "teacher"
  ${Else}
    StrCpy $Role "student"
  ${EndIf}
  StrCpy $Launch "1"
FunctionEnd

; --- install -------------------------------------------------------------------------------------
Section "Classroom PC manager"
  ${If} $Role == "teacher"
    Call InstallTeacher
  ${Else}
    Call InstallStudent
  ${EndIf}
  ; The language both programs start in (chosen in the setup window).
  ${If} $Lang != ""
    WriteRegStr HKLM "Software\Vimora" "Language" $Lang
  ${EndIf}
SectionEnd

; Running programs can't be overwritten but can be renamed: move them aside, the new files go in.
Function InstallStudent
  !insertmacro Step "start"
  StrCpy $ExeName "vimora-student.exe"
  StrCpy $InPlace "0"
  ; A student computer still in the old folder: updated there if it is frozen (or if that can't
  ; be told — the safe way), moved here otherwise.
  ${If} ${FileExists} "${LEGACY}\vimora-client.exe"
  ${AndIf} "${LEGACY}" != "$INSTDIR"
    nsExec::Exec '"$PLUGINSDIR\vimora-student.exe" is-frozen'
    Pop $0
    ${If} $0 != "1"
      StrCpy $INSTDIR "${LEGACY}"
      StrCpy $ExeName "vimora-client.exe"
      StrCpy $InPlace "1"
    ${EndIf}
  ${EndIf}
  SetOutPath "$INSTDIR"
  ; Keep the watchdog from restarting the old service while files are swapped.
  nsExec::Exec '"$SYSDIR\schtasks.exe" /change /tn "Vimora Service Watchdog" /disable'
  Pop $0
  nsExec::Exec '"$SYSDIR\schtasks.exe" /end /tn "Vimora Service"'
  Pop $0
  Sleep 1500
  ; The program's folder is locked down by the service (only SYSTEM may change it): an
  ; installer run by hand takes it back first.
  nsExec::Exec '"$SYSDIR\takeown.exe" /f "$INSTDIR" /r /d y'
  Pop $0
  nsExec::Exec '"$SYSDIR\icacls.exe" "$INSTDIR" /reset /T /C'
  Pop $0
  !insertmacro Step "files"
  Call DeleteOldFiles
  System::Call 'kernel32::GetTickCount() i .r9'
  ${If} ${FileExists} "$INSTDIR\$ExeName"
    Rename "$INSTDIR\$ExeName" "$INSTDIR\vimora-student.old-$9.exe"
  ${EndIf}
  File "/oname=$ExeName" "${BINDIR}\vimora-student.exe"
  File "/oname=vimora.ico" "vimora.ico"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  ; The new program is in place: the service is back at once (its registrations are made
  ; right after, without anyone waiting for them), and the watchdog works again.
  !insertmacro Step "restart"
  nsExec::Exec '"$SYSDIR\schtasks.exe" /change /tn "Vimora Service Watchdog" /enable'
  Pop $0
  nsExec::Exec '"$SYSDIR\schtasks.exe" /run /tn "Vimora Service"'
  Pop $0
  ; The program registers itself: service, sign-in start, firewall, update checks, the files
  ; folder and its (hidden) entry in the program list.
  !insertmacro Step "setup"
  nsExec::Exec /TIMEOUT=90000 '"$INSTDIR\$ExeName" setup'
  Pop $0
  ${If} $0 != "0"
    !insertmacro Step "setup-failed"
    DetailPrint "Student setup failed (exit: $0). Previous installation files have been retained."
    ${If} $Lang == "ru"
      MessageBox MB_OK|MB_ICONSTOP "Не удалось завершить настройку ученической программы (код: $0). Старая установка сохранена. Проверьте права и защиту диска, затем повторите установку." /SD IDOK
    ${Else}
      MessageBox MB_OK|MB_ICONSTOP "Student setup failed (exit: $0). Previous installation files were retained. Check permissions and disk protection, then retry." /SD IDOK
    ${EndIf}
    SetErrorLevel 1
    Quit
  ${EndIf}
  ${If} $InPlace != "1"
    Call RemoveLegacyStudent
  ${EndIf}
  SetShellVarContext all
  Delete "$SMPROGRAMS\Vimora Student.lnk"
  Delete "$SMPROGRAMS\Classroom PC manager — Ученик.lnk"
  Delete "$SMPROGRAMS\Classroom PC manager — Student.lnk"
  ${If} $Lang == "ru"
    CreateShortcut "$SMPROGRAMS\Classroom PC manager — Ученик.lnk" "$INSTDIR\$ExeName" "about"
  ${Else}
    CreateShortcut "$SMPROGRAMS\Classroom PC manager — Student.lnk" "$INSTDIR\$ExeName" "about"
  ${EndIf}
  !insertmacro Step "done"
  nsExec::Exec '"$SYSDIR\schtasks.exe" /change /tn "Vimora Service Watchdog" /enable'
  Pop $0
  ${If} $Launch == "1"
    Exec '"$WINDIR\explorer.exe" "$INSTDIR\$ExeName"'
  ${EndIf}
FunctionEnd

; The 0.3.27 student program in C:\Program Files\Vimora (this computer was just moved here).
Function RemoveLegacyStudent
  ${If} "${LEGACY}" == "$INSTDIR"
    Return
  ${EndIf}
  ${IfNot} ${FileExists} "${LEGACY}\vimora-client.exe"
    Return
  ${EndIf}
  nsExec::Exec '"$SYSDIR\taskkill.exe" /F /IM vimora-client.exe'
  Pop $0
  Sleep 1000
  ${If} ${FileExists} "${LEGACY}\vimora-server.exe"
    ; A teacher program lives there too: only the student's files go.
    Delete /REBOOTOK "${LEGACY}\vimora-client.exe"
  ${Else}
    RMDir /r /REBOOTOK "${LEGACY}"
  ${EndIf}
FunctionEnd

Function InstallTeacher
  SetOutPath "$INSTDIR"
  System::Call 'kernel32::GetTickCount() i .r9'
  ${If} ${FileExists} "$INSTDIR\vimora-teacher.exe"
    Rename "$INSTDIR\vimora-teacher.exe" "$INSTDIR\vimora-teacher.old-$9.exe"
  ${EndIf}
  File "${BINDIR}\vimora-teacher.exe"
  File "/oname=vimora.ico" "vimora.ico"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  ; Student computers connect on TCP 47801.
  nsExec::Exec '"$SYSDIR\netsh.exe" advfirewall firewall delete rule name="Vimora Console"'
  Pop $0
  nsExec::Exec '"$SYSDIR\netsh.exe" advfirewall firewall delete rule name="Vimora Teacher"'
  Pop $0
  nsExec::Exec '"$SYSDIR\netsh.exe" advfirewall firewall add rule name="Vimora Teacher" dir=in action=allow protocol=TCP localport=47801 program="$INSTDIR\vimora-teacher.exe"'
  Pop $0
  ; Remove the old current-user shortcut as well as the common one.
  SetShellVarContext current
  Delete "$SMPROGRAMS\Vimora.lnk"
  Delete "$SMPROGRAMS\Classroom PC manager.lnk"
  Delete "$DESKTOP\Vimora.lnk"
  Delete "$DESKTOP\Classroom PC manager.lnk"
  SetShellVarContext all
  Delete "$SMPROGRAMS\Vimora.lnk"
  Delete "$SMPROGRAMS\Vimora Teacher.lnk"
  Delete "$DESKTOP\Vimora.lnk"
  Delete "$SMPROGRAMS\Classroom PC manager.lnk"
  Delete "$SMPROGRAMS\Classroom PC manager — Учитель.lnk"
  Delete "$SMPROGRAMS\Classroom PC manager — Teacher.lnk"
  ${If} $Lang == "ru"
    CreateShortcut "$SMPROGRAMS\Classroom PC manager — Учитель.lnk" "$INSTDIR\vimora-teacher.exe"
  ${Else}
    CreateShortcut "$SMPROGRAMS\Classroom PC manager — Teacher.lnk" "$INSTDIR\vimora-teacher.exe"
  ${EndIf}
  CreateShortcut "$DESKTOP\Classroom PC manager.lnk" "$INSTDIR\vimora-teacher.exe"
  ; File action belongs to the teacher role; keep the student's reverse action separate.
  ${If} $Lang == "ru"
    WriteRegStr HKLM "SOFTWARE\Classes\*\shell\VimoraSendToStudents" "MUIVerb" "Отправить ученикам"
  ${Else}
    WriteRegStr HKLM "SOFTWARE\Classes\*\shell\VimoraSendToStudents" "MUIVerb" "Send to students"
  ${EndIf}
  WriteRegStr HKLM "SOFTWARE\Classes\*\shell\VimoraSendToStudents" "Icon" '$\"$INSTDIR\vimora-teacher.exe$\",0'
  WriteRegStr HKLM "SOFTWARE\Classes\*\shell\VimoraSendToStudents" "MultiSelectModel" "Single"
  WriteRegStr HKLM "SOFTWARE\Classes\*\shell\VimoraSendToStudents\command" "" '$\"$INSTDIR\vimora-teacher.exe$\" send-to-students -- $\"%1$\"'
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
  ; Starts with Windows and keeps running (in the taskbar / tray).
  DeleteRegValue HKLM "${RUNKEY}" "VimoraConsole"
  WriteRegStr HKLM "${RUNKEY}" "VimoraTeacher" '"$INSTDIR\vimora-teacher.exe"'
  WriteRegStr HKLM "${UNKEY}" "DisplayName" "Classroom PC manager"
  WriteRegStr HKLM "${UNKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${UNKEY}" "Publisher" "VEYMAY"
  WriteRegStr HKLM "${UNKEY}" "DisplayIcon" "$INSTDIR\vimora.ico"
  WriteRegStr HKLM "${UNKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "${UNKEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKLM "${UNKEY}" "URLInfoAbout" "https://github.com/V-LST/Classroom-PC-Manager-V"
  WriteRegDWORD HKLM "${UNKEY}" "NoModify" 1
  WriteRegDWORD HKLM "${UNKEY}" "NoRepair" 1
  DeleteRegValue HKLM "${UNKEY}" "NoRemove"
  DeleteRegValue HKLM "${UNKEY}" "SystemComponent"
  ; The 0.3.27 teacher program in C:\Program Files\Vimora.
  ${If} "${LEGACY}" != "$INSTDIR"
  ${AndIf} ${FileExists} "${LEGACY}\vimora-server.exe"
    nsExec::Exec '"$SYSDIR\taskkill.exe" /F /IM vimora-server.exe'
    Pop $0
    Sleep 1000
    ${If} ${FileExists} "${LEGACY}\vimora-client.exe"
      Delete /REBOOTOK "${LEGACY}\vimora-server.exe"
    ${Else}
      RMDir /r /REBOOTOK "${LEGACY}"
    ${EndIf}
  ${EndIf}
  ; After its own update (silent) the program comes back; a new install starts it too.
  ${If} $Silent == "1"
  ${OrIf} $Launch == "1"
    Exec '"$WINDIR\explorer.exe" "$INSTDIR\vimora-teacher.exe"'
  ${EndIf}
FunctionEnd

; Deletes the files earlier updates moved aside (those still running are skipped).
Function DeleteOldFiles
  Delete "$INSTDIR\vimora-client.old.exe"
  Delete "$INSTDIR\vimora-server.old.exe"
  FindFirst $0 $1 "$INSTDIR\vimora-*.old-*.exe"
  ${DoWhile} $1 != ""
    Delete "$INSTDIR\$1"
    FindNext $0 $1
  ${Loop}
  FindClose $0
FunctionEnd

; --- uninstall -----------------------------------------------------------------------------------
Function un.onInit
  StrCpy $ByTeacher "0"
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/BYTEACHER" $R1
  ${IfNot} ${Errors}
    StrCpy $ByTeacher "1"
  ${EndIf}
  ; On a student computer only the teacher removes Vimora (the service runs this with
  ; /BYTEACHER when the teacher asks for it).
  ${If} ${FileExists} "$INSTDIR\vimora-student.exe"
  ${OrIf} ${FileExists} "$INSTDIR\vimora-client.exe"
    ${If} $ByTeacher != "1"
      MessageBox MB_OK|MB_ICONSTOP "$(UnTeacherOnly)" /SD IDOK
      Abort
    ${EndIf}
  ${EndIf}
FunctionEnd

Section "Uninstall"
  ${If} ${RunningX64}
    SetRegView 64
    ${DisableX64FSRedirection}
  ${EndIf}
  nsExec::Exec '"$SYSDIR\taskkill.exe" /F /IM vimora-teacher.exe'
  Pop $0
  nsExec::Exec '"$SYSDIR\taskkill.exe" /F /IM vimora-server.exe'
  Pop $0
  ; Nothing of Vimora may stay: settings it changed, pairing, every user's files.
  StrCpy $ExeName ""
  ${If} ${FileExists} "$INSTDIR\vimora-student.exe"
    StrCpy $ExeName "vimora-student.exe"
  ${ElseIf} ${FileExists} "$INSTDIR\vimora-client.exe"
    StrCpy $ExeName "vimora-client.exe"
  ${EndIf}
  ${If} $ExeName != ""
    nsExec::Exec '"$SYSDIR\schtasks.exe" /change /tn "Vimora Service Watchdog" /disable'
    Pop $0
    nsExec::Exec '"$SYSDIR\taskkill.exe" /F /IM $ExeName'
    Pop $0
    nsExec::ExecToLog '"$INSTDIR\$ExeName" purge'
    Pop $0
    ${If} $0 == 3
      ; Frozen (UWF / Shadow Defender): deleting now would come back after a restart. The
      ; freeze is switched off; after the restart the service finishes the uninstall.
      nsExec::Exec '"$SYSDIR\schtasks.exe" /change /tn "Vimora Service Watchdog" /enable'
      Pop $0
      nsExec::Exec '"$SYSDIR\schtasks.exe" /run /tn "Vimora Service"'
      Pop $0
      MessageBox MB_OK|MB_ICONINFORMATION "$(UnFrozen)" /SD IDOK
      SetErrorLevel 3
      Quit
    ${EndIf}
  ${EndIf}
  nsExec::Exec '"$SYSDIR\taskkill.exe" /F /IM vimora-student.exe'
  Pop $0
  nsExec::Exec '"$SYSDIR\taskkill.exe" /F /IM vimora-client.exe'
  Pop $0
  nsExec::Exec '"$SYSDIR\netsh.exe" advfirewall firewall delete rule name="Vimora Console"'
  Pop $0
  nsExec::Exec '"$SYSDIR\netsh.exe" advfirewall firewall delete rule name="Vimora Agent"'
  Pop $0
  nsExec::Exec '"$SYSDIR\netsh.exe" advfirewall firewall delete rule name="Vimora Teacher"'
  Pop $0
  nsExec::Exec '"$SYSDIR\netsh.exe" advfirewall firewall delete rule name="Vimora Student"'
  Pop $0
  nsExec::Exec '"$SYSDIR\schtasks.exe" /end /tn "Vimora Service"'
  Pop $0
  nsExec::Exec '"$SYSDIR\schtasks.exe" /delete /tn "Vimora Service" /f'
  Pop $0
  nsExec::Exec '"$SYSDIR\schtasks.exe" /delete /tn "Vimora Service Watchdog" /f'
  Pop $0
  nsExec::Exec '"$SYSDIR\schtasks.exe" /delete /tn "Vimora Update" /f'
  Pop $0
  nsExec::Exec '"$SYSDIR\schtasks.exe" /delete /tn "Vimora Updater" /f'
  Pop $0
  nsExec::Exec '"$SYSDIR\schtasks.exe" /delete /tn "Vimora Updater Boot" /f'
  Pop $0
  nsExec::Exec '"$SYSDIR\schtasks.exe" /delete /tn "Vimora Agent" /f'
  Pop $0
  nsExec::Exec '"$SYSDIR\schtasks.exe" /delete /tn "Vimora Student" /f'
  Pop $0
  nsExec::Exec '"$SYSDIR\schtasks.exe" /delete /tn "Vimora Remove" /f'
  Pop $0
  DeleteRegValue HKLM "${RUNKEY}" "VimoraAgent"
  DeleteRegValue HKLM "${RUNKEY}" "VimoraStudent"
  DeleteRegValue HKLM "${RUNKEY}" "VimoraConsole"
  DeleteRegValue HKLM "${RUNKEY}" "VimoraTeacher"
  DeleteRegKey HKLM "SOFTWARE\Classes\*\shell\VimoraSendToStudents"
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
  DeleteRegKey HKLM "${UNKEY}"
  DeleteRegKey HKLM "Software\Vimora"
  SetShellVarContext current
  Delete "$SMPROGRAMS\Vimora.lnk"
  Delete "$DESKTOP\Vimora.lnk"
  Delete "$SMPROGRAMS\Classroom PC manager.lnk"
  Delete "$DESKTOP\Classroom PC manager.lnk"
  SetShellVarContext all
  Delete "$SMPROGRAMS\Vimora.lnk"
  Delete "$DESKTOP\Vimora.lnk"
  Delete "$SMPROGRAMS\Classroom PC manager.lnk"
  Delete "$DESKTOP\Classroom PC manager.lnk"
  Delete "$SMPROGRAMS\Classroom PC manager — Учитель.lnk"
  Delete "$SMPROGRAMS\Classroom PC manager — Teacher.lnk"
  Delete "$SMPROGRAMS\Classroom PC manager — Ученик.lnk"
  Delete "$SMPROGRAMS\Classroom PC manager — Student.lnk"
  RMDir /r /REBOOTOK "$INSTDIR"
  ReadEnvStr $0 ProgramData
  ${If} $0 != ""
    RMDir /r "$0\Vimora"
  ${EndIf}
SectionEnd
