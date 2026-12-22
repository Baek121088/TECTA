# TECTA

[English](README.md) · **한국어**

![TECTA에서 2층 건물에 얹은 기와지붕](docs/images/roof.png)

TECTA는 Windows용 건축 장면 편집기입니다. 벽, 바닥, 지붕, 계단, 창문, 울타리,
가구를 미터 단위로 그리고 재질과 조명을 입힌 뒤 GLB, glTF, OBJ, USD, FBX로
내보냅니다. 만든 건물은 언제든 다시 고칠 수 있습니다.

- **벽과 층:** 한 층의 높이를 바꾸면 위층도 함께 움직입니다.
- **지붕:** 건물을 클릭하면 기와가 깔린 지붕이 올라가고, 높이와 처마를 끌어서
  바꿉니다.
- **라이브러리:** 모델과 재질을 그림으로 보고 끌어다 놓습니다.
- **F1:** 모든 기능과 단축키를 검색합니다.
- **Python 스크립트와 AI(MCP):** 화면에서 하는 작업을 명령으로도 할 수 있습니다.

초기 데모 버전(0.0.1)입니다. 작업 파일은 따로 복사해 두세요. 화면은 아직
영어입니다.

## 실행

Windows 10 또는 11(64비트)과 DirectX 12나 Vulkan을 지원하는 GPU가 필요합니다.

1. [Releases](https://github.com/Baek121088/TECTA/releases)에서
   `tecta-0.0.1-windows-x64.zip`을 받아 압축을 풉니다.
2. `tecta.exe`를 실행합니다. 설치는 필요 없습니다.

코드 서명이 없어 Windows가 실행 전에 경고할 수 있습니다.
[SECURITY.md](SECURITY.md)를 참고하세요.

사용법은 [사용 안내서](docs/user-guide.md)(영어)에, 직접 빌드하는 방법은
[영어 README](README.md#build-from-source)에 있습니다.

## 라이선스

[MIT 라이선스](LICENSE)로 공개한 오픈소스입니다. 함께 쓰인 라이브러리, 글꼴,
아이콘의 라이선스는 `THIRD-PARTY-LICENSES`에 있습니다.
