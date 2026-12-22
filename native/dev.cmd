@echo off
rem 개발판 실행: native\dev.cmd   (데이터는 ~/.simple-ssh-client-dev, 처음 켤 때 설치판에서 복사)
cd /d "%~dp0"
cargo run -p ssh-gui --bin simple-ssh-client %*
