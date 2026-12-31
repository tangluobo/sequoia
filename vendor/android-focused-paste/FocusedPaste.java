package org.tomato.adbpaste;

import android.view.accessibility.AccessibilityNodeInfo;
import com.android.uiautomator.testrunner.UiAutomatorTestCase;
import java.lang.reflect.Method;
import java.util.ArrayDeque;

/** Performs Android's paste action only on the active editable field. */
public final class FocusedPaste extends UiAutomatorTestCase {
    public void testPaste() throws Exception {
        AccessibilityNodeInfo field;
        try {
            Object device = getClass().getMethod("getUiDevice").invoke(this);
            Object bridge = member(device, "getAutomatorBridge");
            field = awaitFocusedField(bridge);
        } catch (ReflectiveOperationException | RuntimeException unavailable) {
            // Android's shell UiAutomator implementation varies by version.
            field = null;
        }
        if (field == null) {
            System.out.println("TOMATO_FOCUSED_PASTE_UNAVAILABLE");
            return;
        }
        try {
            boolean supported = field.getActionList().contains(AccessibilityNodeInfo.AccessibilityAction.ACTION_PASTE);
            boolean applied = supported && field.performAction(AccessibilityNodeInfo.ACTION_PASTE);
            System.out.println(applied ? "TOMATO_FOCUSED_PASTE_OK" : "TOMATO_FOCUSED_PASTE_UNAVAILABLE");
        } finally {
            field.recycle();
        }
    }

    private static AccessibilityNodeInfo awaitFocusedField(Object bridge) throws Exception {
        // WebView exposes the focused virtual node after accessibility initializes.
        for (int attempt = 0; attempt < 20; attempt++) {
            AccessibilityNodeInfo root = (AccessibilityNodeInfo) member(bridge, "getRootInActiveWindow");
            if (root != null) {
                try {
                    AccessibilityNodeInfo field = findEditable(root);
                    if (field != null) return field;
                } finally { root.recycle(); }
            }
            Thread.sleep(100);
        }
        return null;
    }

    private static AccessibilityNodeInfo findEditable(AccessibilityNodeInfo root) {
        AccessibilityNodeInfo direct = root.findFocus(AccessibilityNodeInfo.FOCUS_INPUT);
        if (direct != null) {
            if (editable(direct)) return direct;
            direct.recycle();
        }
        ArrayDeque<AccessibilityNodeInfo> queue = new ArrayDeque<>();
        queue.add(AccessibilityNodeInfo.obtain(root));
        try {
            for (int visited = 0; !queue.isEmpty() && visited < 600; visited++) {
                AccessibilityNodeInfo node = queue.removeFirst();
                if (editable(node)) return node;
                try {
                    for (int index = 0; index < node.getChildCount() && queue.size() < 600; index++) {
                        AccessibilityNodeInfo child = node.getChild(index);
                        if (child != null) queue.add(child);
                    }
                } finally { node.recycle(); }
            }
        } finally {
            while (!queue.isEmpty()) queue.remove().recycle();
        }
        return null;
    }

    private static boolean editable(AccessibilityNodeInfo node) {
        return node.isFocused() && node.isEditable() && node.isEnabled() && node.isVisibleToUser();
    }

    private static Object member(Object owner, String name) throws ReflectiveOperationException {
        for (Class<?> type = owner.getClass(); type != null; type = type.getSuperclass()) {
            try {
                Method method = type.getDeclaredMethod(name);
                method.setAccessible(true);
                return method.invoke(owner);
            } catch (NoSuchMethodException ignored) {
                // The Android bridge may inherit the method from its base class.
            }
        }
        throw new NoSuchMethodException(name);
    }
}
