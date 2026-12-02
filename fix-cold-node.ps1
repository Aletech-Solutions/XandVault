# Run this ON THE COLD STORAGE SERVER (192.168.0.4) to:
#  1. Print this node's identity (host/port/token) for reference.
#  2. Remove a stray self-referencing peer entry ("Home HDD" -> itself)
#     left over from earlier testing, which is meaningless clutter.

$cfg = Get-Content "$env:APPDATA\XandVault\config.json" | ConvertFrom-Json
$token = $cfg.api_token

Write-Host "=== This cold-storage node's identity ===" -ForegroundColor Cyan
Write-Host "Host: 192.168.0.4   Port: 8787   Token: $token"
Write-Host ""

Write-Host "=== Current peers on this node ===" -ForegroundColor Cyan
$peersJson = curl.exe -s "http://127.0.0.1:8787/api/peers" -H "Authorization: Bearer $token"
Write-Host $peersJson
$peers = $peersJson | ConvertFrom-Json

foreach ($p in $peers) {
    if ($p.base_url -like "*192.168.0.4*" -or $p.base_url -like "*127.0.0.1*") {
        Write-Host ""
        Write-Host "Removing stray self-referencing peer '$($p.name)' -> $($p.base_url)" -ForegroundColor Yellow
        curl.exe -s -X DELETE "http://127.0.0.1:8787/api/peers/$($p.id)" -H "Authorization: Bearer $token" | Out-Null
        Write-Host "Removed." -ForegroundColor Green
    }
}

Write-Host ""
Write-Host "=== Peers after cleanup ===" -ForegroundColor Cyan
curl.exe -s "http://127.0.0.1:8787/api/peers" -H "Authorization: Bearer $token"
Write-Host ""
Write-Host ""
Write-Host "Next: on the GAMING PC, add THIS node as a peer from its own" -ForegroundColor Magenta
Write-Host "node dashboard (Settings -> Open dashboard -> Peers -> Add peer):" -ForegroundColor Magenta
Write-Host "  Name:     Cold Storage"
Write-Host "  Base URL: http://192.168.0.4:8787"
Write-Host "  Token:    $token"
