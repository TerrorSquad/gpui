gpui_platform_linux: On X11, windows use an opaque visual when no compositing manager runs, so they
no longer stay black under Mesa's lavapipe before 24.0. The compositing manager check now reads the
`_NET_WM_CM_S<screen>` selection by screen number.
