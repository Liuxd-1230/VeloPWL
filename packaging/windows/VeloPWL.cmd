@echo off
cd /d "%~dp0"
echo Starting VeloPWL Power Electronics Workbench...
"%~dp0velopwl-server.exe" --open %*
