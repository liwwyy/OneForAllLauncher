package oneforall.elyby.skin;

import java.lang.reflect.Method;
import java.util.Collection;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Objects;
import java.util.UUID;
import java.util.WeakHashMap;

/** Replaces only the selected player's decoded skin, after native validation. */
final class ForcedSkin {
    private static final ThreadLocal<Boolean> LOOKUP = new ThreadLocal<>();
    private static final Map<Object, Object> ORIGINALS = new WeakHashMap<>();

    private ForcedSkin() {}

    static boolean lookingUp() {
        return Boolean.TRUE.equals(LOOKUP.get());
    }

    static synchronized Object pack(Object original, Class<?> propertyType) throws ReflectiveOperationException {
        for (Map.Entry<Object, Object> entry : ORIGINALS.entrySet()) {
            Object marker = entry.getKey();
            if (marker != null && marker.getClass() == propertyType && Objects.equals(original, entry.getValue())) {
                return marker;
            }
        }
        // The game's cache keys by packed property. Use a stable marker while
        // the corresponding original is in use, without keeping old profiles alive.
        Object marker = propertyType.getConstructor(String.class, String.class)
                .newInstance("oneforall.force-skin", UUID.randomUUID().toString());
        ORIGINALS.put(marker, original);
        return marker;
    }

    @SuppressWarnings({"rawtypes", "unchecked"})
    static Object unpack(Object service, Object property, Class<?> resultType, boolean local)
            throws ReflectiveOperationException {
        Object original;
        synchronized (ForcedSkin.class) {
            if (!ORIGINALS.containsKey(property)) return null;
            original = ORIGINALS.get(property);
        }
        LOOKUP.set(true);
        try {
            Object base = original == null ? resultType.getField("EMPTY").get(null)
                    : service.getClass().getMethod("unpackTextures", property.getClass()).invoke(service, original);
            try {
                ClassLoader loader = service.getClass().getClassLoader();
                Class<?> textureType = Class.forName("com.mojang.authlib.minecraft.MinecraftProfileTexture", true, loader);
                Object verified = local ? null : ElybyTextures.verifiedTextures(service);
                Object replacement = local ? localSkin(loader)
                        : verified == null ? null : resultType.getMethod("skin").invoke(verified);
                if (replacement == null || base == null) return base;
                Object cape = resultType.getMethod("cape").invoke(base);
                Object elytra = resultType.getMethod("elytra").invoke(base);
                Method signatureState = resultType.getMethod("signatureState");
                // Native validation already ran for the original cape/elytra.
                // A PNG served locally must never be represented as signed.
                Object signature = local ? Enum.valueOf((Class<? extends Enum>) signatureState.getReturnType(), "UNSIGNED")
                        : signatureState.invoke(cape == null && elytra == null ? verified : base);
                return resultType.getConstructor(textureType, textureType, textureType, signatureState.getReturnType())
                        .newInstance(replacement, cape, elytra, signature);
            } catch (ReflectiveOperationException | RuntimeException unavailable) {
                return base;
            }
        } finally {
            LOOKUP.remove();
        }
    }

    @SuppressWarnings({"rawtypes", "unchecked"})
    static Object legacy(Object original, Object service, Object profile, UUID id, String name, boolean local) {
        if (!(original instanceof Map)) return original;
        LOOKUP.set(true);
        try {
            ClassLoader loader = service.getClass().getClassLoader();
            Class<? extends Enum> kinds = (Class<? extends Enum>) Class.forName(
                    "com.mojang.authlib.minecraft.MinecraftProfileTexture$Type", true, loader);
            Object kind = Enum.valueOf(kinds, "SKIN");
            Object skin;
            if (local) {
                skin = localSkin(loader);
            } else {
                Class<?> type = profile.getClass();
                Object query = type.getConstructor(UUID.class, String.class).newInstance(id, name);
                Object result = service.getClass().getMethod("fillProfileProperties", type, boolean.class)
                        .invoke(service, query, true);
                if (result == null || !ElybyTextures.matches(result, id) || !hasSignedTexture(result)) return original;
                Method decode = service.getClass().getMethod("getTextures", type, boolean.class);
                skin = ((Map<?, ?>) decode.invoke(service, result, true)).get(kind);
            }
            if (skin == null) return original;
            Map<Object, Object> merged = new LinkedHashMap<>((Map<?, ?>) original);
            merged.put(kind, skin);
            return merged;
        } catch (ReflectiveOperationException | RuntimeException unavailable) {
            return original;
        } finally {
            LOOKUP.remove();
        }
    }

    private static boolean hasSignedTexture(Object profile) throws ReflectiveOperationException {
        Object properties = ElybyTextures.access(profile, "properties", "getProperties");
        Collection<?> textures = (Collection<?>) properties.getClass().getMethod("get", Object.class)
                .invoke(properties, "textures");
        for (Object property : textures) {
            if (Boolean.TRUE.equals(property.getClass().getMethod("hasSignature").invoke(property))) return true;
        }
        return false;
    }

    private static Object localSkin(ClassLoader loader) throws ReflectiveOperationException {
        return Class.forName("oneforall.localskin.LocalTextures", false, null)
                .getMethod("skinTexture", ClassLoader.class).invoke(null, loader);
    }
}
