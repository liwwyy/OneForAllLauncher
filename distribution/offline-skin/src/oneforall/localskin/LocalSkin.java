package oneforall.localskin;

import java.awt.image.BufferedImage;
import java.io.File;
import javax.imageio.ImageIO;

/** Changes only the local client player. No network, account registration or uploads. */
public final class LocalSkin {
    private static Object texture;
    private static boolean attempted;

    public static synchronized Object skin(Object original, Object player) {
        try {
            if (System.getProperty("oneforall.localSkin.path") == null) return original;
            String path = original == null ? "" : original.toString();
            ClassLoader loader = player.getClass().getClassLoader();
            Class<?> local = Class.forName("net.minecraft.unmapped.C_57778754", false, loader);
            if (!local.isInstance(player)) return original;
            boolean force = "local".equals(System.getProperty("oneforall.forceSkin"));
            if (force && !LocalTextures.matchesPlayer(player)) return original;
            if (!force && original != null && !path.equals("minecraft:textures/entity/steve.png")
                    && !path.equals("minecraft:textures/entity/alex.png")) return original;
            if (attempted) return texture == null ? original : texture;
            attempted = true;
            BufferedImage image = ImageIO.read(new File(System.getProperty("oneforall.localSkin.path")));
            if (image == null || image.getWidth() != 64 || image.getHeight() != 64) {
                throw new IllegalArgumentException("A 64 x 64 PNG is required");
            }
            Class<?> dynamic = Class.forName("net.minecraft.unmapped.C_66554568", true, loader);
            Object imageTexture = dynamic.getConstructor(BufferedImage.class).newInstance(image);
            Class<?> minecraft = Class.forName("net.minecraft.client.Minecraft", true, loader);
            Object client = minecraft.getMethod("m_20213497").invoke(null);
            Object manager = minecraft.getMethod("m_65924382").invoke(client);
            texture = manager.getClass().getMethod("m_87114534", String.class, dynamic)
                    .invoke(manager, "oneforall-local-skin", imageTexture);
            return texture;
        } catch (Throwable error) {
            if (!attempted) attempted = true;
            System.err.println("[OneForAll local skin] Could not load the local PNG; keeping the default skin.");
            return original;
        }
    }

    public static Object model(Object original, Object player) {
        try {
            Class<?> local = Class.forName("net.minecraft.unmapped.C_57778754", false, player.getClass().getClassLoader());
            if (!local.isInstance(player)) return original;
            Object selected = player.getClass().getMethod("m_68930603").invoke(player);
            if (selected != null && selected == texture) {
                return Boolean.getBoolean("oneforall.localSkin.slim") ? "slim" : "default";
            }
        } catch (ReflectiveOperationException | RuntimeException error) {
            return original;
        }
        return original;
    }
}
