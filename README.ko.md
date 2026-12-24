<h1 align="center">TECTA</h1>

<p align="center">
  <b>미터 단위로 건물을 그리고, 영화처럼 빛을 비추고, 게임 엔진으로 가져가세요.</b><br>
  Rust로 만든 Windows용 무료 오픈소스 건축 편집기입니다.
</p>

<p align="center">
  <a href="https://github.com/Baek121088/TECTA/releases/latest"><img alt="download" src="https://img.shields.io/github/v/release/Baek121088/TECTA?label=download&color=2f6fd0"></a>
  <img alt="Windows 10/11" src="https://img.shields.io/badge/Windows-10%20%7C%2011-444">
  <a href="LICENSE"><img alt="MIT 라이선스" src="https://img.shields.io/badge/license-MIT-444"></a>
  <a href="https://discord.gg/YERpe9RBXU"><img alt="Discord" src="https://img.shields.io/badge/Discord-join-5865F2?logo=discord&logoColor=white"></a>
  <a href="https://www.youtube.com/@BAEK_19nm"><img alt="YouTube" src="https://img.shields.io/badge/YouTube-BAEK__19nm-FF0000?logo=youtube&logoColor=white"></a>
</p>

<p align="center"><a href="README.md">English</a> · <b>한국어</b></p>

![해 질 녘 조명을 켠, 슬레이트 돔이 있는 둥근 모퉁이 건물](docs/images/hero-night.jpg)

<p align="center"><sub>TECTA의 명령으로 짓고 TECTA 화면에서 찍었습니다. <a href="#이-건물">만든 방법</a></sub></p>

## 왜 특별한가요

**건물이 계속 건물로 남습니다.** 벽, 층, 지붕, 창문이 삼각형 덩어리가 아니라 원래
의미 그대로 저장됩니다. 한 층을 높이면 위층이 함께 올라가고, 창문을 옮기면 벽이
다시 메워집니다.

**어떤 평면에도 맞는 지붕.** 건물을 클릭하면 용마루와 골이 제대로 맞물린 지붕이
기와나 슬레이트까지 깔린 채 올라갑니다. 높이와 처마는 손잡이로 끕니다.

**완성된 부품 162개.** 중세, 근대, 현대 유럽풍의 문, 창문, 간판, 난간, 조명, 거리
소품이 들어 있습니다. 문을 벽에 끌어다 놓으면 벽이 알아서 뚫립니다.

**보이는 화면이 곧 사진입니다.** 시간대, 하늘, 조명, 노출, 카메라를 작업 화면에서
바로 조절하고 F9로 찍습니다.

**사람, 스크립트, AI가 같은 명령을 씁니다.** Claude Code나 Codex 같은 AI가 쓰는 MCP
도구 114개를 Python에서도 그대로 쓰고, 그 결과도 Ctrl+Z로 되돌립니다.

**온전히 내 것입니다.** MIT 라이선스이고, 계정도 데이터 수집도 없습니다. 프로젝트는
내 PC에 파일로 저장됩니다.

![건물을 열어 놓은 TECTA 편집 화면](docs/images/editor.jpg)

| 기와가 깔린 지붕 | 재질 라이브러리 |
| --- | --- |
| ![기와가 깔린 지붕](docs/images/roof.png) | ![재질 라이브러리](docs/images/materials.png) |

## 누구에게 좋은가요

| 이런 분이라면 | 이렇게 쓸 수 있습니다 |
| --- | --- |
| **게임·배경 아티스트** | 그럴듯한 건물로 거리를 만들고 GLB, glTF, FBX, USD, OBJ로 Unreal, Unity, Godot, Blender에 가져갑니다 |
| **인디 개발자** | 문, 창문, 지붕을 하나하나 모델링하지 않고 바로 씁니다 |
| **건축가·학생** | 매스와 입면을 미터 단위로 시험하고 좋은 빛에서 보여 줍니다 |
| **영상·애니메이션 제작자** | 세트를 짓고 카메라를 놓아 구도를 미리 찾습니다 |
| **만들기를 좋아하는 분** | Python으로 건물을 생성하거나 AI와 함께 짓습니다 |

BIM이나 시공 도면 프로그램은 아닙니다. 축척 도면, 물량 산출, IFC는 지원하지 않습니다.

## 이 건물

<p align="center">
  <img src="docs/images/hero-day.jpg" width="49%" alt="낮에 본 건물 전체">
  <img src="docs/images/dome.jpg" width="49%" alt="슬레이트 돔과 다락창">
  <img src="docs/images/balconies.jpg" width="49%" alt="쌍기둥 사이의 반원형 돌 발코니">
  <img src="docs/images/street.jpg" width="49%" alt="1층 카페">
</p>

사진 한 장을 보고 다시 지은 프랑스풍 모퉁이 건물입니다. AI가 사진을 찍은 카메라
위치를 계산하고, 벽과 기둥, 발코니, 가로등까지 TECTA의 명령으로 놓았습니다. 프로젝트
하나에 주변 거리까지 객체가 6,500여 개 들어 있습니다. 사진은 모두 TECTA 화면을 찍은 것이고, 하늘에
생긴 작은 점만 지웠습니다.

## 다운로드

**[최신 버전 받기](https://github.com/Baek121088/TECTA/releases/latest)**

- **설치형 `tecta-<버전>-setup.exe`(추천):** 관리자 권한 없이 설치되고, 시작 메뉴에
  추가되며 `.tecta` 파일이 TECTA로 열립니다. Windows **설정 › 앱**에서 제거해도 만든
  프로젝트는 남습니다.
- **무설치형 `tecta-<버전>-windows-x64.zip`:** 압축을 풀고 `tecta.exe`를 실행합니다.

Windows 10 또는 11(64비트)과 DirectX 12나 Vulkan을 지원하는 GPU가 필요합니다.

> [!NOTE]
> 초기 데모 버전입니다. 작업 파일은 따로 복사해 두세요. 화면은 아직 영어입니다. 코드
> 서명이 없어 Windows가 실행 전에 경고할 수 있습니다.
> [SECURITY.md](SECURITY.md)를 참고하세요.

새 버전이 나오면 TECTA를 켤 때 업데이트할지 묻고, 동의하면 앱 안에서 바로
업데이트합니다. 0.0.1에는 이 기능이 없어 최신 버전을 한 번 직접 받아야 합니다.

## 여섯 단계로 첫 건물 짓기

1. **L** – 벽을 그립니다.
2. **O** – 창문과 문을 냅니다.
3. **G** – 건물을 클릭해 지붕을 올립니다.
4. **C** – 재질을 칠합니다.
5. **Ctrl+Space** – 문, 조명, 가구를 끌어다 놓습니다.
6. **F7** – 빛을 고르고 **F9**로 사진을 찍습니다.

**F1**을 누르면 모든 기능과 단축키를 찾을 수 있습니다. 자세한 사용법은
[사용 안내서](docs/user-guide.md), 명령 목록은 [명령 표](docs/commands.md), 저장과
복구는 [프로젝트 파일](docs/project-files.md)에 있습니다(영어).

설치형은 `문서\TECTA`에, 무설치형은 실행한 폴더에 작업을 저장합니다.

## 커뮤니티

- **[Discord](https://discord.gg/YERpe9RBXU)** – 질문, 아이디어, 만든 건물 자랑
- **[YouTube](https://www.youtube.com/@BAEK_19nm)** – 영상
- **[Issues](https://github.com/Baek121088/TECTA/issues)** – 버그 신고와 기능 요청

직접 빌드하는 방법은 [영어 README](README.md#build-from-source)에 있습니다.

## 라이선스

[MIT 라이선스](LICENSE)로 공개한 오픈소스입니다. 함께 쓰인 라이브러리, 글꼴,
아이콘의 라이선스는 `THIRD-PARTY-LICENSES`에 있습니다.
