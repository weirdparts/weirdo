# Repository instructions

Before changing chip/board support, startup or memory layouts, runtime adapters,
the C ABI, project templates, or Weirdo build/upload/flash behavior, read
[runtime support maintenance](docs/internal/development/runtime-support.md).
Apply its cross-runtime checks and default recovery requirements to each affected
board. Keep unsupported combinations explicit and unavailable in generated projects.

For a new chip, board, or persistent boot path, also follow the
[bring-up playbook](docs/internal/development/board-bringup-playbook.md).
Keep development probes and hardware evidence under `docs/internal/development/`;
public examples and READMEs describe supported user workflows.
