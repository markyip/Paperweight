; Register as an Open-with / Default apps candidate without stealing
; Explorer's .pdf / .epub default.
; Tauri's APP_ASSOCIATE still creates the ProgIDs; we snapshot the previous
; extension default in NSIS_HOOK_PREINSTALL (before Tauri overwrites it)
; and restore it in NSIS_HOOK_POSTINSTALL.

!macro BackupExtDefault EXT FILECLASS
  ReadRegStr $R0 SHCTX "Software\Classes\.${EXT}" ""
  WriteRegStr SHCTX "Software\Classes\.${EXT}" "${FILECLASS}_backup" "$R0"
!macroend

!macro RestoreExtDefault EXT FILECLASS
  ReadRegStr $R0 SHCTX "Software\Classes\.${EXT}" "${FILECLASS}_backup"
  StrCmp $R0 "" restore_empty_${EXT} restore_prev_${EXT}
  restore_empty_${EXT}:
    DeleteRegValue SHCTX "Software\Classes\.${EXT}" ""
    Goto restore_done_${EXT}
  restore_prev_${EXT}:
    WriteRegStr SHCTX "Software\Classes\.${EXT}" "" "$R0"
  restore_done_${EXT}:
    DeleteRegValue SHCTX "Software\Classes\.${EXT}" "${FILECLASS}_backup"
    WriteRegStr SHCTX "Software\Classes\.${EXT}\OpenWithProgids" "${FILECLASS}" ""
!macroend

!macro RemoveLegacyPageviewer
  DeleteRegKey SHCTX "Software\Classes\Pageviewer.PDF"
  DeleteRegKey SHCTX "Software\Classes\Pageviewer.EPUB"
  DeleteRegKey SHCTX "Software\Classes\Applications\Pageviewer.exe"
  DeleteRegValue SHCTX "Software\Classes\.pdf\OpenWithProgids" "Pageviewer.PDF"
  DeleteRegValue SHCTX "Software\Classes\.epub\OpenWithProgids" "Pageviewer.EPUB"
  DeleteRegValue SHCTX "Software\RegisteredApplications" "Pageviewer"
  DeleteRegKey SHCTX "Software\Pageviewer"
!macroend

; Explorer cover thumbnails (../thumbnails). The CLSID must match CLSID_THUMBS there.
!define THUMBS_CLSID "{E780F019-DC3F-4E34-8199-CF70F55558D9}"
!define THUMBS_SHELLEX "shellex\{e357fccd-a995-4576-b01f-234630154e96}"
!define THUMBS_DLL "paperweight_thumbs.dll"
!define THUMBS_SOURCE "${__FILEDIR__}\..\target\thumbnails\release\${THUMBS_DLL}"

; Explorer may still have the old DLL loaded. A loaded DLL can be renamed but
; not overwritten, so move it aside and clear leftovers on the next install.
!macro RetireThumbsDll
  Delete "$INSTDIR\${THUMBS_DLL}.old"
  Delete "$INSTDIR\${THUMBS_DLL}"
  IfFileExists "$INSTDIR\${THUMBS_DLL}" 0 +2
    Rename "$INSTDIR\${THUMBS_DLL}" "$INSTDIR\${THUMBS_DLL}.old"
!macroend

; Paperweight's own file type always gets our handler. For everyone else's, add
; one only when nothing provides thumbnails yet, in SystemFileAssociations: the
; last place Explorer looks, so a handler installed later still wins.
!macro RegisterThumbs EXT FILECLASS
  WriteRegStr SHCTX "Software\Classes\${FILECLASS}\${THUMBS_SHELLEX}" "" "${THUMBS_CLSID}"
  ReadRegStr $R0 HKCR ".${EXT}\${THUMBS_SHELLEX}" ""
  ReadRegStr $R1 HKCR "SystemFileAssociations\.${EXT}\${THUMBS_SHELLEX}" ""
  StrCmp "$R0$R1" "" 0 +2
    WriteRegStr SHCTX "Software\Classes\SystemFileAssociations\.${EXT}\${THUMBS_SHELLEX}" "" "${THUMBS_CLSID}"
!macroend

!macro UnregisterThumbs EXT FILECLASS
  DeleteRegKey SHCTX "Software\Classes\${FILECLASS}\${THUMBS_SHELLEX}"
  ReadRegStr $R0 SHCTX "Software\Classes\SystemFileAssociations\.${EXT}\${THUMBS_SHELLEX}" ""
  StrCmp $R0 "${THUMBS_CLSID}" 0 +2
    DeleteRegKey SHCTX "Software\Classes\SystemFileAssociations\.${EXT}\${THUMBS_SHELLEX}"
!macroend

!macro NSIS_HOOK_PREINSTALL
  ; Capture the extension's current default ProgID before Tauri's own
  ; file-association step overwrites it further down in the install.
  !insertmacro BackupExtDefault "pdf" "Paperweight.PDF"
  !insertmacro BackupExtDefault "epub" "Paperweight.EPUB"
!macroend

!macro NSIS_HOOK_POSTINSTALL
  !insertmacro RemoveLegacyPageviewer
  !insertmacro RestoreExtDefault "pdf" "Paperweight.PDF"
  !insertmacro RestoreExtDefault "epub" "Paperweight.EPUB"

  WriteRegStr SHCTX "Software\Paperweight\Capabilities" "ApplicationName" "Paperweight"
  WriteRegStr SHCTX "Software\Paperweight\Capabilities" "ApplicationDescription" "Lightweight PDF / EPUB reader"
  WriteRegStr SHCTX "Software\Paperweight\Capabilities\FileAssociations" ".pdf" "Paperweight.PDF"
  WriteRegStr SHCTX "Software\Paperweight\Capabilities\FileAssociations" ".epub" "Paperweight.EPUB"
  WriteRegStr SHCTX "Software\RegisteredApplications" "Paperweight" "Software\Paperweight\Capabilities"

  !insertmacro RetireThumbsDll
  File "/oname=$INSTDIR\${THUMBS_DLL}" "${THUMBS_SOURCE}"
  ; The installer is 32-bit; Explorer reads the 64-bit CLSID view.
  SetRegView 64
  WriteRegStr SHCTX "Software\Classes\CLSID\${THUMBS_CLSID}" "" "Paperweight Thumbnail Handler"
  WriteRegStr SHCTX "Software\Classes\CLSID\${THUMBS_CLSID}\InprocServer32" "" "$INSTDIR\${THUMBS_DLL}"
  WriteRegStr SHCTX "Software\Classes\CLSID\${THUMBS_CLSID}\InprocServer32" "ThreadingModel" "Apartment"
  !insertmacro RegisterThumbs "pdf" "Paperweight.PDF"
  !insertmacro RegisterThumbs "epub" "Paperweight.EPUB"

  System::Call "shell32::SHChangeNotify(i,i,i,i) (0x08000000, 0x1000, 0, 0)"
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  SetRegView 64
  !insertmacro UnregisterThumbs "pdf" "Paperweight.PDF"
  !insertmacro UnregisterThumbs "epub" "Paperweight.EPUB"
  DeleteRegKey SHCTX "Software\Classes\CLSID\${THUMBS_CLSID}"
  !insertmacro RetireThumbsDll
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  DeleteRegValue SHCTX "Software\Classes\.pdf\OpenWithProgids" "Paperweight.PDF"
  DeleteRegValue SHCTX "Software\Classes\.epub\OpenWithProgids" "Paperweight.EPUB"
  DeleteRegValue SHCTX "Software\RegisteredApplications" "Paperweight"
  DeleteRegKey SHCTX "Software\Paperweight"
  System::Call "shell32::SHChangeNotify(i,i,i,i) (0x08000000, 0x1000, 0, 0)"
!macroend
