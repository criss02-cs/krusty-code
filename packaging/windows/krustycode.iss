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

[Languages]
Name: "italian"; MessagesFile: "compiler:Languages\Italian.isl"

[Tasks]
Name: "path"; Description: "Aggiungi il comando krustycode al PATH"; GroupDescription: "Terminale:"
Name: "contextfiles"; Description: "«Apri con Krusty Code» nel menu dei file"; GroupDescription: "Esplora file:"
Name: "contextfolders"; Description: "«Apri con Krusty Code» nel menu delle cartelle"; GroupDescription: "Esplora file:"
Name: "openwith"; Description: "Krusty Code in «Apri con» per i file di codice e di testo"; GroupDescription: "Esplora file:"
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\..\target\release\{#Exe}"; DestDir: "{app}"; Flags: ignoreversion
; Creata da packaging/release/licenses.sh: in una prova locale può mancare.
Source: "..\..\licenses\*"; DestDir: "{app}\licenses"; Flags: ignoreversion skipifsourcedoesntexist

[Icons]
Name: "{autoprograms}\Krusty Code"; Filename: "{app}\{#Exe}"
Name: "{autodesktop}\Krusty Code"; Filename: "{app}\{#Exe}"; Tasks: desktopicon

[Registry]
; Menu dei file (tutti i tipi).
Root: HKA; Subkey: "Software\Classes\*\shell\KrustyCode"; ValueType: string; ValueName: ""; ValueData: "Apri con Krusty Code"; Flags: uninsdeletekey; Tasks: contextfiles
Root: HKA; Subkey: "Software\Classes\*\shell\KrustyCode"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\{#Exe}"; Tasks: contextfiles
Root: HKA; Subkey: "Software\Classes\*\shell\KrustyCode\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#Exe}"" ""%1"""; Tasks: contextfiles

; Menu di una cartella e dello sfondo di una cartella aperta.
Root: HKA; Subkey: "Software\Classes\Directory\shell\KrustyCode"; ValueType: string; ValueName: ""; ValueData: "Apri con Krusty Code"; Flags: uninsdeletekey; Tasks: contextfolders
Root: HKA; Subkey: "Software\Classes\Directory\shell\KrustyCode"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\{#Exe}"; Tasks: contextfolders
Root: HKA; Subkey: "Software\Classes\Directory\shell\KrustyCode\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#Exe}"" ""%V"""; Tasks: contextfolders
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\KrustyCode"; ValueType: string; ValueName: ""; ValueData: "Apri con Krusty Code"; Flags: uninsdeletekey; Tasks: contextfolders
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\KrustyCode"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\{#Exe}"; Tasks: contextfolders
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\KrustyCode\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#Exe}"" ""%V"""; Tasks: contextfolders

; "Apri con": il programma e un tipo di file suo, proposto per le estensioni sotto.
Root: HKA; Subkey: "Software\Classes\Applications\{#Exe}"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "Krusty Code"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Applications\{#Exe}\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\{#Exe},0"
Root: HKA; Subkey: "Software\Classes\Applications\{#Exe}\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#Exe}"" ""%1"""
Root: HKA; Subkey: "Software\Classes\{#Progid}"; ValueType: string; ValueName: ""; ValueData: "File di Krusty Code"; Flags: uninsdeletekey; Tasks: openwith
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
begin
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('path') then
    AddToPath;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    RemoveFromPath;
end;
