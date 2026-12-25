# rshot

가볍고 빠른 Windows 영역 캡처 도구 (Rust). Claude Code 같은 하네스에 이미지 붙여넣기용.

- **Ctrl+Shift+A** → 커서가 있는 모니터를 즉시 스냅샷 → 드래그로 영역 선택 (전체 캡처 없음)
- 도구: 박스 / 글씨(한글 IME) / 자동 증가 번호, 색상 5종, Ctrl+Z 되돌리기
- **Enter** (또는 `복사 ⏎`) → PNG 를 클립보드에 복사 + `%USERPROFILE%\Pictures\rshot\` 에 저장
- Esc 취소, 트레이 아이콘 우클릭 → 종료
- 출력: **PNG**, 긴 변 최대 **1568px** 로 다운스케일 (비전 모델이 어차피 그 이상은 줄여서 봄 → 용량/토큰 절약, 글자 선명도 유지)
- Claude Code 에서는 `Alt+V`(Windows) 로 클립보드 이미지를 붙여넣거나 저장된 파일 경로를 입력

단축키 변경: `rshot.exe ctrl+alt+KeyS`

## 빌드

```
cargo build --release
```

GitHub Actions 가 `windows-latest` 에서 빌드하고 `rshot.exe` 를 아티팩트로 올립니다.

## 알려진 제한 (v0.1)

- 모니터별 DPI 가 다른 멀티모니터 환경은 아직 미검증
- 텍스트 편집 중 이동/수정 불가 (되돌리기 후 재입력)
