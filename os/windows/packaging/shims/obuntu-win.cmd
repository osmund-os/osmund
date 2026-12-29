@echo off
setlocal DisableDelayedExpansion
"%~dp0osmund-win.exe" %*
exit /b %ERRORLEVEL%
