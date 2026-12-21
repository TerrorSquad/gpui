gpui_platform_linux: On X11, windows no longer stay black under Mesa's lavapipe before 24.0 when no
compositing manager runs: they use an opaque visual there, unless the X server has a GPU. The
compositing manager check now reads the `_NET_WM_CM_S<screen>` selection by screen number.
