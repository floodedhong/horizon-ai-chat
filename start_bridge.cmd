@echo off
setlocal
cd /d "%~dp0"

where python >nul 2>nul
if errorlevel 1 (
  echo [AiChat] Python 3.11+ not found in PATH. Install Python and try again.
  pause
  exit /b 1
)

if "%OPENROUTER_API_KEY%"=="" (
  echo [AiChat] Note: OPENROUTER_API_KEY is not set in this window.
  echo [AiChat] If your bridge/config uses OpenRouter, run:
  echo         setx OPENROUTER_API_KEY "sk-or-v1-..."
  echo [AiChat] then reopen this window. Ignore if you use another provider or mock mode.
  echo.
)

python "%~dp0bridge\ai_chat_bridge.py" --config "%~dp0bridge\config"
echo.
echo [AiChat] Bridge exited.
pause
