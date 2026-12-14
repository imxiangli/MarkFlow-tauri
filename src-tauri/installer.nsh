; SHCTX follows the install mode chosen by the user (current user / all users).

!macro registerMarkFlowType EXT
  WriteRegStr SHCTX "Software\MarkFlowTauri\Capabilities\FileAssociations" ".${EXT}" "MarkFlow.Tauri.${EXT}"
  WriteRegNone SHCTX "Software\Classes\.${EXT}\OpenWithProgids" "MarkFlow.Tauri.${EXT}"
  WriteRegStr SHCTX "Software\Classes\MarkFlow.Tauri.${EXT}" "" "MarkFlow .${EXT} document"
  WriteRegStr SHCTX "Software\Classes\MarkFlow.Tauri.${EXT}\DefaultIcon" "" '"$INSTDIR\${MAINBINARYNAME}.exe",0'
  WriteRegStr SHCTX "Software\Classes\MarkFlow.Tauri.${EXT}\shell\open\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" "%1"'
!macroend

!macro unregisterMarkFlowType EXT
  DeleteRegValue SHCTX "Software\Classes\.${EXT}\OpenWithProgids" "MarkFlow.Tauri.${EXT}"
  DeleteRegKey SHCTX "Software\Classes\MarkFlow.Tauri.${EXT}"
!macroend

!macro markFlowTypes ACTION
  !insertmacro ${ACTION} md
  !insertmacro ${ACTION} markdown
  !insertmacro ${ACTION} mdown
  !insertmacro ${ACTION} mkd
  !insertmacro ${ACTION} mkdn
  !insertmacro ${ACTION} mdwn
  !insertmacro ${ACTION} mdtxt
  !insertmacro ${ACTION} mdtext
  !insertmacro ${ACTION} mdx
  !insertmacro ${ACTION} rmd
  !insertmacro ${ACTION} qmd
  !insertmacro ${ACTION} txt
  !insertmacro ${ACTION} text
  !insertmacro ${ACTION} log
  !insertmacro ${ACTION} csv
  !insertmacro ${ACTION} tsv
  !insertmacro ${ACTION} ini
  !insertmacro ${ACTION} conf
  !insertmacro ${ACTION} cfg
  !insertmacro ${ACTION} toml
  !insertmacro ${ACTION} json
  !insertmacro ${ACTION} jsonc
  !insertmacro ${ACTION} yaml
  !insertmacro ${ACTION} yml
  !insertmacro ${ACTION} xml
  !insertmacro ${ACTION} html
  !insertmacro ${ACTION} htm
  !insertmacro ${ACTION} css
  !insertmacro ${ACTION} scss
  !insertmacro ${ACTION} js
  !insertmacro ${ACTION} mjs
  !insertmacro ${ACTION} cjs
  !insertmacro ${ACTION} jsx
  !insertmacro ${ACTION} ts
  !insertmacro ${ACTION} tsx
  !insertmacro ${ACTION} vue
  !insertmacro ${ACTION} py
  !insertmacro ${ACTION} pyw
  !insertmacro ${ACTION} rb
  !insertmacro ${ACTION} php
  !insertmacro ${ACTION} sh
  !insertmacro ${ACTION} bash
  !insertmacro ${ACTION} zsh
  !insertmacro ${ACTION} fish
  !insertmacro ${ACTION} ps1
  !insertmacro ${ACTION} c
  !insertmacro ${ACTION} h
  !insertmacro ${ACTION} cpp
  !insertmacro ${ACTION} hpp
  !insertmacro ${ACTION} cc
  !insertmacro ${ACTION} cs
  !insertmacro ${ACTION} java
  !insertmacro ${ACTION} kt
  !insertmacro ${ACTION} go
  !insertmacro ${ACTION} rs
  !insertmacro ${ACTION} swift
  !insertmacro ${ACTION} sql
  !insertmacro ${ACTION} lua
  !insertmacro ${ACTION} pl
!macroend

!macro NSIS_HOOK_POSTINSTALL
  WriteRegStr SHCTX "Software\RegisteredApplications" "MarkFlow Tauri" "Software\MarkFlowTauri\Capabilities"
  WriteRegStr SHCTX "Software\MarkFlowTauri\Capabilities" "ApplicationName" "MarkFlow Tauri"
  WriteRegStr SHCTX "Software\MarkFlowTauri\Capabilities" "ApplicationDescription" "Markdown, text and source code editor"
  !insertmacro markFlowTypes registerMarkFlowType

  WriteRegStr SHCTX "Software\Classes\Directory\shell\MarkFlowTauri" "" "Open with MarkFlow"
  WriteRegStr SHCTX "Software\Classes\Directory\shell\MarkFlowTauri" "Icon" '"$INSTDIR\${MAINBINARYNAME}.exe",0'
  WriteRegStr SHCTX "Software\Classes\Directory\shell\MarkFlowTauri\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" "%V"'
  WriteRegStr SHCTX "Software\Classes\Directory\Background\shell\MarkFlowTauri" "" "Open with MarkFlow"
  WriteRegStr SHCTX "Software\Classes\Directory\Background\shell\MarkFlowTauri" "Icon" '"$INSTDIR\${MAINBINARYNAME}.exe",0'
  WriteRegStr SHCTX "Software\Classes\Directory\Background\shell\MarkFlowTauri\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" "%V"'
  WriteRegStr SHCTX "Software\Classes\*\shell\MarkFlowTauri" "" "Open with MarkFlow"
  WriteRegStr SHCTX "Software\Classes\*\shell\MarkFlowTauri" "Icon" '"$INSTDIR\${MAINBINARYNAME}.exe",0'
  WriteRegStr SHCTX "Software\Classes\*\shell\MarkFlowTauri\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" "%1"'
  System::Call 'shell32::SHChangeNotify(i, i, p, p) v (0x08000000, 0, 0, 0)'
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  DeleteRegValue SHCTX "Software\RegisteredApplications" "MarkFlow Tauri"
  DeleteRegKey SHCTX "Software\MarkFlowTauri\Capabilities"
  !insertmacro markFlowTypes unregisterMarkFlowType
  DeleteRegKey SHCTX "Software\Classes\Directory\shell\MarkFlowTauri"
  DeleteRegKey SHCTX "Software\Classes\Directory\Background\shell\MarkFlowTauri"
  DeleteRegKey SHCTX "Software\Classes\*\shell\MarkFlowTauri"
!macroend
