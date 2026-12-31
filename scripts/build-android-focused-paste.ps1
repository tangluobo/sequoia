param(
    [Parameter(Mandatory)][string] $Jdk,
    [Parameter(Mandatory)][string] $AndroidJar,
    [Parameter(Mandatory)][string] $D8Jar,
    [string] $Output = 'crates/services/assets/adb/tomato-focused-paste.jar'
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$source = Join-Path $root 'vendor/android-focused-paste'
$temporary = [IO.Directory]::CreateTempSubdirectory('tomato-focused-paste-').FullName
try {
    $classes = Join-Path $temporary 'classes'
    [void][IO.Directory]::CreateDirectory($classes)
    & (Join-Path $Jdk 'bin/javac') --release 8 -Xlint:-options -cp $AndroidJar -d $classes (Join-Path $source 'UiAutomatorTestCase.java') (Join-Path $source 'FocusedPaste.java')
    if ($LASTEXITCODE -ne 0) { throw 'Focused-paste Java compilation failed' }
    $jar = Join-Path $temporary 'tomato-focused-paste.jar'
    & (Join-Path $Jdk 'bin/java') -cp $D8Jar com.android.tools.r8.D8 --min-api 21 --lib $AndroidJar --classpath $classes --output $jar (Join-Path $classes 'org/tomato/adbpaste/FocusedPaste.class')
    if ($LASTEXITCODE -ne 0) { throw 'Focused-paste DEX compilation failed' }
    Copy-Item -LiteralPath $jar -Destination $Output
    Get-FileHash -Algorithm SHA256 -LiteralPath $Output
} finally {
    $resolved = (Resolve-Path -LiteralPath $temporary).Path
    if ($resolved -eq $temporary -and (Split-Path -Leaf $resolved).StartsWith('tomato-focused-paste-')) {
        Remove-Item -LiteralPath $resolved -Recurse -Force
    }
}
