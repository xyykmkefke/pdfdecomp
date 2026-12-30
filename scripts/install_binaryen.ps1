$ErrorActionPreference = "Stop"
$version = "version_134.a"
$expected = "ef0abc38c2ff255e767709ee8796597bfb728f3eb5715eed9041b6398ac7ed16"
$url = "https://github.com/WebAssembly/binaryen/releases/download/$version/binaryen-$version-x86_64-windows.tar.gz"
$temp = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { [System.IO.Path]::GetTempPath() }
$archive = Join-Path $temp "binaryen.tar.gz"
$dir = Join-Path $temp "binaryen"
curl.exe -sSL --retry 3 -o $archive $url
if ($LASTEXITCODE -ne 0) { throw "binaryen download failed" }
$hash = (Get-FileHash $archive -Algorithm SHA256).Hash.ToLower()
if ($hash -ne $expected) { throw "binaryen sha256 mismatch: $hash" }
New-Item -ItemType Directory -Force -Path $dir | Out-Null
tar -xzf $archive -C $dir
if ($LASTEXITCODE -ne 0) { throw "binaryen extract failed" }
$exe = (Get-ChildItem -Path $dir -Recurse -Filter wasm-opt.exe | Select-Object -First 1).FullName
if (-not $exe) { throw "wasm-opt.exe not found" }
& $exe --version
if ($LASTEXITCODE -ne 0) { throw "wasm-opt failed to run" }
if ($env:GITHUB_ENV) {
  "WASM_OPT=$exe" | Out-File -FilePath $env:GITHUB_ENV -Encoding utf8 -Append
}
Write-Output "WASM_OPT=$exe"
