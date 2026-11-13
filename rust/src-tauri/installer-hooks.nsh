; Passaggi in più del programma di installazione di MinimalEQ (agganci di Tauri per NSIS).
;
; Disinstallazione: prima di cancellare i file, MinimalEQ stesso (`--uninstall`) si chiude,
; rimette l'uscita audio predefinita di prima e toglie l'avvio con Windows. Chi disinstalla a mano
; sceglie se togliere anche VB-CABLE (di serie: no, può servire ad altri programmi).
; Negli aggiornamenti (/UPDATE) non succede niente di tutto questo.
;
; Testi in italiano (1040) e inglese (1033): NSIS sceglie da solo quello della lingua di Windows,
; e l'inglese per tutte le altre (è la prima lingua in tauri.conf.json).

LangString MEQ_CABLE_ASK 1040 "Vuoi rimuovere anche VB-CABLE?$\r$\n$\r$\nMinimalEQ l'aveva installato per far passare l'audio del PC. Toglilo solo se non lo usi con altri programmi (OBS, Discord, Voicemeeter...).$\r$\n$\r$\nServe il permesso di amministratore; dopo conviene riavviare il PC."
LangString MEQ_CABLE_ASK 1033 "Do you also want to remove VB-CABLE?$\r$\n$\r$\nMinimalEQ installed it to route the PC's audio. Only remove it if you don't use it with other programs (OBS, Discord, Voicemeeter...).$\r$\n$\r$\nAdministrator permission is needed; restarting the PC afterwards is recommended."
LangString MEQ_CABLE_FAIL 1040 "VB-CABLE non è stato rimosso (permesso negato o driver non trovato). Puoi toglierlo dal suo programma di installazione: «Remove Driver»."
LangString MEQ_CABLE_FAIL 1033 "VB-CABLE was not removed (permission denied or driver not found). You can remove it from its own installer: $\"Remove Driver$\"."

!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    StrCpy $R9 ""
    ${IfNot} ${Silent}
    ${AndIf} $PassiveMode <> 1
      MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "$(MEQ_CABLE_ASK)" /SD IDNO IDNO meq_keep_cable
        StrCpy $R9 "cable"
      meq_keep_cable:
    ${EndIf}
    ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --uninstall $R9' $0
    ${If} $R9 == "cable"
    ${AndIf} $0 <> 0
      MessageBox MB_OK|MB_ICONEXCLAMATION "$(MEQ_CABLE_FAIL)" /SD IDOK
    ${EndIf}
  ${EndIf}
!macroend
