# Rhythm

**내 기기에 머무는, 나만의 하루를 위한 커맨드 센터.**

서강대학교 공지를 모아 보관하고, 공지 속 날짜를 캘린더로 정리하고, 나에게 중요한 소식부터 보여 주는 한국어 데스크톱 앱입니다. 계정이 없고, 개인 정보는 이 기기에만 둡니다.

![오늘 화면](docs/screenshots/today.png)

| | |
| --- | --- |
| ![받은 소식](docs/screenshots/inbox.png) | ![검색](docs/screenshots/explore.png) |
| ![공지 읽기](docs/screenshots/reader.png) | ![과제·마감](docs/screenshots/deadlines.png) |

## 기능

- 서강대학교 공개 게시판 공지를 받아 오프라인으로 읽고 검색
- 관심사에 맞춘 추천, 공모전·채용 같은 기회 모아 보기
- 사이버캠퍼스 과제·마감, 캘린더와 할 일, 열람실 빈 좌석 확인
- **AI 에이전트 연결**: Claude Code 같은 AI 에이전트가 터미널에서 `rhythm today` 같은 명령으로 할 일·공지·일정을 확인 (읽기만 하고 아무것도 바꾸지 않음). Claude Code와 Codex에는 사용법을 담은 스킬을 함께 설치
- 필요한 기능만 **설정 → 확장 기능**에서 켜서 사용

## 설치

macOS(Apple Silicon), Windows 11 x64, Linux(x86_64)를 지원합니다. [Releases](https://github.com/Hiyabye/Rhythm/releases)에서 내려받으세요.

- **macOS:** `.dmg`를 열어 Rhythm을 응용 프로그램 폴더로 옮깁니다. Apple 공증을 받지 않아 처음 열 때 경고가 나오면, **시스템 설정 → 개인정보 보호 및 보안**에서 **그래도 열기**를 누릅니다.
- **Windows:** `_x64-setup.exe`를 실행합니다. 코드 서명이 없어 SmartScreen 경고가 나올 수 있습니다.
- **Linux:** `_x86_64.AppImage`를 원하는 폴더에 두고 `chmod +x`로 실행 권한을 준 뒤 실행합니다. 코드 서명이 없고, FUSE(`fusermount3`)가 필요합니다. 처음 실행하면 앱 메뉴에 Rhythm이 추가됩니다.

내려받은 파일의 체크섬이 같은 이름의 `.sha256` 파일과 다르면 실행하지 마세요. Gatekeeper나 Windows 보안 기능은 끄지 마세요.

업데이트는 **설정 → 데이터 및 정보**에서 합니다.

## 개인정보

- 텔레메트리와 사용자 계정이 없습니다. 관심사, 저장·읽음 상태, 검색어, 할 일, 사이버캠퍼스 정보는 기기 밖으로 나가지 않습니다.
- 공지는 서버가 모아 서명해 둔 목록에서 받고, 본문과 첨부 파일은 공지를 열 때 학교 사이트에서 받습니다.
- 백업 파일(`.rhythm-backup`)은 암호화되지 않으니 안전한 곳에 보관하세요.

## 소스에서 빌드

Node.js 22.12 이상과 Rust 1.100 이상이 필요합니다. Windows에서는 Visual Studio C++ 빌드 도구도 필요합니다. 자세한 준비 방법은 [Windows 빌드 안내](docs/WINDOWS.md)에 있습니다.

```sh
npm run desktop          # 개발 모드
npm run desktop:build    # 릴리스 빌드
```

## 라이선스

[GPL-3.0-or-later](LICENSE). 서드파티 라이선스는 [assets/licenses/](assets/licenses/)에 있습니다. 학교 공지와 첨부 자료의 권리는 원저작자에게 있습니다.
