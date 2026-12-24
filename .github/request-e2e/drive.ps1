New-Item -ItemType Directory -Force out | Out-Null
$setup = Get-ChildItem dl -Recurse -Filter '*setup.exe' | Select-Object -First 1
Start-Process $setup.FullName -ArgumentList '/S' -Wait
$exe = Get-ChildItem "$env:LOCALAPPDATA","$env:ProgramFiles" -Recurse -Filter 'aura*.exe' -ErrorAction SilentlyContinue | Where-Object Name -notmatch 'unins|setup' | Select-Object -First 1
Write-Host "app: $($exe.FullName)"
Set-WinUserLanguageList -LanguageList es-HN -Force

# A voice for the microphone, with silence at the end so that it is done talking.
Add-Type -AssemblyName System.Speech
$wav = "$PWD\out\voice.wav"
$s = New-Object System.Speech.Synthesis.SpeechSynthesizer
$s.SetOutputToWaveFile($wav)
$p = New-Object System.Speech.Synthesis.PromptBuilder
$p.AppendBreak([TimeSpan]::FromSeconds(2)); $p.AppendText('Play salsa music by Marc Anthony'); $p.AppendBreak([TimeSpan]::FromSeconds(12))
$s.Speak($p); $s.Dispose()

Push-Location .github/request-e2e
npm init -y | Out-Null; npm i playwright-core@1.55.0 --no-audit --no-fund | Out-Null
Pop-Location
$env:RUST_LOG = 'info,app_lib=debug'
$fake = "--use-fake-device-for-media-stream --use-file-for-fake-audio-capture=$wav"
foreach ($mode in 'granted', 'asked') {
  $extra = if ($mode -eq 'granted') { '--use-fake-ui-for-media-stream' } else { '' }
  # The runner is elevated, and an elevated WebView2 only listens to the machine's policy.
  $key = 'HKLM:\Software\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments'
  New-Item -Path $key -Force | Out-Null
  $browser = "--remote-debugging-port=9222 --remote-allow-origins=* $fake $extra"
  Set-ItemProperty -Path $key -Name 'aura-app.exe' -Value $browser
  $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = $browser
  $app = Start-Process $exe.FullName -PassThru
  Start-Sleep 8
  Get-CimInstance Win32_Process -Filter "name='msedgewebview2.exe'" | Select-Object -First 1 -ExpandProperty CommandLine | Write-Host
  node .github/request-e2e/drive.mjs $mode
  Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
  Start-Sleep 4
}
Get-ChildItem "$env:APPDATA\com.hck0n3.aura" | Out-Host
Copy-Item "$env:APPDATA\com.hck0n3.aura\*.log*" out -ErrorAction SilentlyContinue
Copy-Item "$env:APPDATA\com.hck0n3.aura\logs" out -Recurse -ErrorAction SilentlyContinue
Get-ChildItem out -Recurse -Filter '*.log*' | ForEach-Object { Write-Host "== $($_.Name)"; Get-Content $_ -Tail 250 }
exit 0
