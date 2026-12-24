; Installer di Krusty Code per Windows (Inno Setup 6).
;
;   cargo build --release -p editor
;   iscc /DAppVersion=0.1.0 packaging\windows\krustycode.iss
;
; Produce dist\KrustyCode-setup.exe (OutputBaseFilename e OutputDir si cambiano con /F e /O).
; Di default si installa per l'utente, senza permessi da amministratore, in
; %LOCALAPPDATA%\Programs\Krusty Code; il dialogo iniziale permette di installarlo per
; tutti (Programmi, HKLM). Opzioni, tutte scelte di default:
;   - il comando `krustycode` nel PATH (dell'utente o di sistema);
;   - "Apri con Krusty Code" nel menu dei file, delle cartelle e dello sfondo di una
;     cartella (su Windows 11 è sotto "Mostra altre opzioni": il menu nuovo vuole un
;     pacchetto MSIX firmato);
;   - Krusty Code in "Apri con" per i file di codice e di testo (mai l'app predefinita).
; La disinstallazione toglie tutto, PATH compreso.
;
; Gli aggiornamenti (`crates/app/src/update.rs`) lo avviano con /SILENT e:
;   /WAITPID=<id>    il processo da aspettare prima di toccare l'exe;
;   /LOCK=<file>     tenuto aperto finché l'installer lavora;
;   /REOPEN=<exe>    da avviare alla fine con `--updated`, anche se non è andata bene.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif

#define Exe "krustycode.exe"
#define Progid "KrustyCode.File"

[Setup]
AppId={{CE08F289-5522-4DBF-896F-E2F50F40E508}
AppName=Krusty Code
AppVersion={#AppVersion}
AppVerName=Krusty Code {#AppVersion}
AppPublisher=Cristiano Aloigi
DefaultDirName={autopf}\Krusty Code
DefaultGroupName=Krusty Code
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\..\dist
OutputBaseFilename=KrustyCode-setup
SetupIconFile=..\..\crates\app\assets\krustycode.ico
UninstallDisplayIcon={app}\{#Exe}
UninstallDisplayName=Krusty Code
ChangesEnvironment=yes
ChangesAssociations=yes
CloseApplications=yes
WizardStyle=modern
Compression=lzma2
SolidCompression=yes

; La lingua si sceglie all'inizio (proposta: quella del sistema) e finisce in `language.txt`
; accanto all'exe: l'editor la usa finché nelle impostazioni non se ne sceglie un'altra. Un
; aggiornamento tiene quella di prima, che Inno Setup ritrova dal `Name`: non va cambiato.
; Una lingua nuova: una riga qui, i suoi messaggi sotto con il codice di
; `editor_i18n::LANGUAGES`.
[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "italian"; MessagesFile: "compiler:Languages\Italian.isl"

[CustomMessages]
english.Code=en
english.OpenWith=Open with Krusty Code
english.FileType=Krusty Code File
english.TerminalGroup=Terminal:
english.ExplorerGroup=File Explorer:
english.PathTask=Add the krustycode command to the PATH
english.FilesTask=“Open with Krusty Code” in the menu of files
english.FoldersTask=“Open with Krusty Code” in the menu of folders
english.OpenWithTask=Krusty Code in “Open with” for code and text files
italian.Code=it
italian.OpenWith=Apri con Krusty Code
italian.FileType=File di Krusty Code
italian.TerminalGroup=Terminale:
italian.ExplorerGroup=Esplora file:
italian.PathTask=Aggiungi il comando krustycode al PATH
italian.FilesTask=«Apri con Krusty Code» nel menu dei file
italian.FoldersTask=«Apri con Krusty Code» nel menu delle cartelle
italian.OpenWithTask=Krusty Code in «Apri con» per i file di codice e di testo

[Tasks]
Name: "path"; Description: "{cm:PathTask}"; GroupDescription: "{cm:TerminalGroup}"
Name: "contextfiles"; Description: "{cm:FilesTask}"; GroupDescription: "{cm:ExplorerGroup}"
Name: "contextfolders"; Description: "{cm:FoldersTask}"; GroupDescription: "{cm:ExplorerGroup}"
Name: "openwith"; Description: "{cm:OpenWithTask}"; GroupDescription: "{cm:ExplorerGroup}"
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\..\target\release\{#Exe}"; DestDir: "{app}"; Flags: ignoreversion
; Creata da packaging/release/licenses.sh: in una prova locale può mancare.
Source: "..\..\licenses\*"; DestDir: "{app}\licenses"; Flags: ignoreversion skipifsourcedoesntexist

[UninstallDelete]
Type: files; Name: "{app}\self-update.txt"
Type: files; Name: "{app}\language.txt"

[Icons]
Name: "{autoprograms}\Krusty Code"; Filename: "{app}\{#Exe}"
Name: "{autodesktop}\Krusty Code"; Filename: "{app}\{#Exe}"; Tasks: desktopicon

[Registry]
; Menu dei file (tutti i tipi).
Root: HKA; Subkey: "Software\Classes\*\shell\KrustyCode"; ValueType: string; ValueName: ""; ValueData: "{cm:OpenWith}"; Flags: uninsdeletekey; Tasks: contextfiles
Root: HKA; Subkey: "Software\Classes\*\shell\KrustyCode"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\{#Exe}"; Tasks: contextfiles
Root: HKA; Subkey: "Software\Classes\*\shell\KrustyCode\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#Exe}"" ""%1"""; Tasks: contextfiles

; Menu di una cartella e dello sfondo di una cartella aperta.
Root: HKA; Subkey: "Software\Classes\Directory\shell\KrustyCode"; ValueType: string; ValueName: ""; ValueData: "{cm:OpenWith}"; Flags: uninsdeletekey; Tasks: contextfolders
Root: HKA; Subkey: "Software\Classes\Directory\shell\KrustyCode"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\{#Exe}"; Tasks: contextfolders
Root: HKA; Subkey: "Software\Classes\Directory\shell\KrustyCode\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#Exe}"" ""%V"""; Tasks: contextfolders
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\KrustyCode"; ValueType: string; ValueName: ""; ValueData: "{cm:OpenWith}"; Flags: uninsdeletekey; Tasks: contextfolders
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\KrustyCode"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\{#Exe}"; Tasks: contextfolders
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\KrustyCode\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#Exe}"" ""%V"""; Tasks: contextfolders

; "Apri con": il programma e un tipo di file suo, proposto per le estensioni sotto.
Root: HKA; Subkey: "Software\Classes\Applications\{#Exe}"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "Krusty Code"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Applications\{#Exe}\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\{#Exe},0"
Root: HKA; Subkey: "Software\Classes\Applications\{#Exe}\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#Exe}"" ""%1"""
Root: HKA; Subkey: "Software\Classes\{#Progid}"; ValueType: string; ValueName: ""; ValueData: "{cm:FileType}"; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\{#Progid}\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\{#Exe},0"; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\{#Progid}\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#Exe}"" ""%1"""; Tasks: openwith

#dim Exts[69] { \
  ".txt", ".md", ".markdown", ".rs", ".toml", ".json", ".jsonc", ".py", ".pyi", ".js", \
  ".mjs", ".cjs", ".jsx", ".ts", ".mts", ".cts", ".tsx", ".cs", ".csproj", ".sln", \
  ".slnx", ".props", ".targets", ".xml", ".yaml", ".yml", ".ini", ".cfg", ".conf", ".log", \
  ".csv", ".html", ".htm", ".css", ".scss", ".sh", ".bash", ".zsh", ".ps1", ".psm1", \
  ".bat", ".cmd", ".c", ".h", ".cpp", ".hpp", ".cc", ".go", ".java", ".kt", \
  ".swift", ".sql", ".lua", ".rb", ".php", ".vue", ".svelte", ".graphql", ".proto", ".dockerfile", \
  ".gitignore", ".gitattributes", ".editorconfig", ".env", ".lock", ".diff", ".patch", ".tex", ".svg" \
}
#define I
#sub OpenWith
Root: HKA; Subkey: "Software\Classes\{#Exts[I]}\OpenWithProgids"; ValueType: string; ValueName: "{#Progid}"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\{#Exe}\SupportedTypes"; ValueType: string; ValueName: "{#Exts[I]}"; ValueData: ""
#endsub
#for {I = 0; I < DimOf(Exts); I++} OpenWith

[Run]
Filename: "{app}\{#Exe}"; Description: "{cm:LaunchProgram,Krusty Code}"; Flags: nowait postinstall skipifsilent

[Code]
const
  SYNCHRONIZE = $100000;
  WAIT_OBJECT_0 = 0;

function OpenProcess(Access: DWORD; Inherit: BOOL; Pid: DWORD): THandle;
  external 'OpenProcess@kernel32.dll stdcall';
function WaitForSingleObject(Handle: THandle; Milliseconds: DWORD): DWORD;
  external 'WaitForSingleObject@kernel32.dll stdcall';
function CloseHandle(Handle: THandle): BOOL;
  external 'CloseHandle@kernel32.dll stdcall';

var
  Lock: TFileStream;
  Reopen: String;

{ The process of /WAITPID has ended; it writes its session before. }
function IsOver(Pid: DWORD): Boolean;
var
  Process: THandle;
begin
  Process := OpenProcess(SYNCHRONIZE, False, Pid);
  Result := Process = 0;
  if not Result then
  begin
    Result := WaitForSingleObject(Process, 60000) = WAIT_OBJECT_0;
    CloseHandle(Process);
  end;
end;

function InitializeSetup: Boolean;
var
  Name: String;
  Pid: Integer;
begin
  Result := True;
  Name := ExpandConstant('{param:LOCK}');
  if Name <> '' then
    try
      Lock := TFileStream.Create(Name, fmOpenReadWrite or fmShareExclusive);
    except
      { Another one is at work. }
      Result := False;
      exit;
    end;
  Pid := StrToIntDef(ExpandConstant('{param:WAITPID|0}'), 0);
  if Pid <> 0 then
    Result := IsOver(Pid);
  { Otherwise the editor is still open. }
  if Result then
    Reopen := ExpandConstant('{param:REOPEN}');
end;

procedure DeinitializeSetup;
var
  Code: Integer;
begin
  if Lock <> nil then
    Lock.Free;
  if Reopen <> '' then
    Exec(Reopen, '--updated', '', SW_SHOWNORMAL, ewNoWait, Code);
end;

function EnvRoot: Integer;
begin
  if IsAdminInstallMode then
    Result := HKEY_LOCAL_MACHINE
  else
    Result := HKEY_CURRENT_USER;
end;

function EnvKey: String;
begin
  if IsAdminInstallMode then
    Result := 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment'
  else
    Result := 'Environment';
end;

{ Where Dir is in the list (1-based, in Paths), 0 if it is not. }
function PathIndex(Paths, Dir: String): Integer;
begin
  Result := Pos(';' + Uppercase(Dir) + ';', ';' + Uppercase(Paths) + ';');
end;

procedure AddToPath;
var
  Paths, Dir: String;
begin
  Dir := ExpandConstant('{app}');
  if not RegQueryStringValue(EnvRoot, EnvKey, 'Path', Paths) then
    Paths := '';
  if PathIndex(Paths, Dir) > 0 then
    exit;
  if (Paths <> '') and (Copy(Paths, Length(Paths), 1) <> ';') then
    Paths := Paths + ';';
  RegWriteExpandStringValue(EnvRoot, EnvKey, 'Path', Paths + Dir);
end;

procedure RemoveFromPath;
var
  Paths, Dir: String;
  P: Integer;
begin
  Dir := ExpandConstant('{app}');
  if not RegQueryStringValue(EnvRoot, EnvKey, 'Path', Paths) then
    exit;
  P := PathIndex(Paths, Dir);
  if P = 0 then
    exit;
  Delete(Paths, P, Length(Dir));
  if (P <= Length(Paths)) and (Copy(Paths, P, 1) = ';') then
    Delete(Paths, P, 1)
  else if P > 1 then
    Delete(Paths, P - 1, 1);
  RegWriteExpandStringValue(EnvRoot, EnvKey, 'Path', Paths);
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Mark: TArrayOfString;
begin
  if CurStep <> ssPostInstall then
    exit;
  if WizardIsTaskSelected('path') then
    AddToPath;
  SetArrayLength(Mark, 1);
  Mark[0] := ExpandConstant('{cm:Code}');
  SaveStringsToUTF8FileWithoutBOM(ExpandConstant('{app}\language.txt'), Mark, False);
  { Here the editor can update itself: for all the users it would need an administrator. }
  if not IsAdminInstallMode then
  begin
    SetArrayLength(Mark, 1);
    Mark[0] := ExpandConstant('{app}');
    SaveStringsToUTF8File(ExpandConstant('{app}\self-update.txt'), Mark, False);
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    RemoveFromPath;
end;
