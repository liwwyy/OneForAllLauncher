package oneforall.elyby.skin;

import java.lang.instrument.ClassFileTransformer;
import java.lang.instrument.Instrumentation;
import java.security.ProtectionDomain;
import org.objectweb.asm.ClassReader;
import org.objectweb.asm.ClassVisitor;
import org.objectweb.asm.ClassWriter;
import org.objectweb.asm.Label;
import org.objectweb.asm.MethodVisitor;
import org.objectweb.asm.Opcodes;
import org.objectweb.asm.Type;

/** Runs after authlib-injector and the local skin capability hooks. */
public final class ElybySkinAgent implements ClassFileTransformer {
    private static final String BRIDGE = "oneforall.elyby.skin.ElybyTextures";
    private static final String PROPERTY = "com/mojang/authlib/properties/Property";
    private static final String TEXTURES = "com/mojang/authlib/minecraft/MinecraftProfileTextures";

    public static void premain(String options, Instrumentation instrumentation) {
        try {
            if (ElybyTextures.configure(options)) {
                instrumentation.addTransformer(new ElybySkinAgent());
            }
        } catch (LinkageError | RuntimeException error) {
            System.err.println("[OneForAll Ely.by skin] Skin fallback unavailable.");
        }
    }

    @Override
    public byte[] transform(ClassLoader loader, String name, Class<?> redefining,
                            ProtectionDomain domain, byte[] bytes) {
        if (!"com/mojang/authlib/services/MinecraftServicesSessionService".equals(name)
                && !"com/mojang/authlib/yggdrasil/YggdrasilMinecraftSessionService".equals(name)) {
            return null;
        }
        try {
            ClassReader reader = new ClassReader(bytes);
            // Install the two hooks together so older Authlib implementations keep their original path.
            boolean[] found = new boolean[3];
            ClassWriter writer = new ClassWriter(reader, ClassWriter.COMPUTE_MAXS);
            reader.accept(new ClassVisitor(Opcodes.ASM9, writer) {
                @Override
                public MethodVisitor visitMethod(int access, String method, String descriptor,
                                                 String signature, String[] exceptions) {
                    MethodVisitor original = super.visitMethod(access, method, descriptor, signature, exceptions);
                    if ((access & (Opcodes.ACC_STATIC | Opcodes.ACC_ABSTRACT | Opcodes.ACC_NATIVE)) != 0) {
                        return original;
                    }
                    if (method.equals("getPackedTextures")
                            && descriptor.equals("(Lcom/mojang/authlib/GameProfile;)L" + PROPERTY + ";")) {
                        found[0] = true;
                        return packedTextures(original);
                    }
                    if (method.equals("unpackTextures") && descriptor.equals("(L" + PROPERTY + ";)L" + TEXTURES + ";")) {
                        found[1] = true;
                        return unpackTextures(original);
                    }
                    if (System.getProperty("oneforall.forceSkin") != null && method.equals("getTextures")
                            && descriptor.equals("(Lcom/mojang/authlib/GameProfile;Z)Ljava/util/Map;")) {
                        found[2] = true;
                        return legacyTextures(original);
                    }
                    return original;
                }
            }, 0);
            return (found[0] && found[1]) || found[2] ? writer.toByteArray() : null;
        } catch (RuntimeException error) {
            return null;
        }
    }

    private static MethodVisitor packedTextures(MethodVisitor original) {
        return new MethodVisitor(Opcodes.ASM9, original) {
            @Override
            public void visitInsn(int opcode) {
                if (opcode == Opcodes.ARETURN) {
                    visitInsn(Opcodes.ICONST_3);
                    visitTypeInsn(Opcodes.ANEWARRAY, "java/lang/Object");
                    // Store the original return value in the first array slot.
                    visitInsn(Opcodes.DUP_X1);
                    visitInsn(Opcodes.SWAP);
                    visitInsn(Opcodes.ICONST_0);
                    visitInsn(Opcodes.SWAP);
                    visitInsn(Opcodes.AASTORE);
                    visitInsn(Opcodes.DUP);
                    visitInsn(Opcodes.ICONST_1);
                    visitVarInsn(Opcodes.ALOAD, 1);
                    visitInsn(Opcodes.AASTORE);
                    storeResultType(this, PROPERTY);
                    invokeBridge(this, "packed", true);
                    visitTypeInsn(Opcodes.CHECKCAST, PROPERTY);
                }
                super.visitInsn(opcode);
            }
        };
    }

    private static MethodVisitor legacyTextures(MethodVisitor original) {
        return new MethodVisitor(Opcodes.ASM9, original) {
            @Override
            public void visitInsn(int opcode) {
                if (opcode == Opcodes.ARETURN) {
                    visitInsn(Opcodes.ICONST_3);
                    visitTypeInsn(Opcodes.ANEWARRAY, "java/lang/Object");
                    visitInsn(Opcodes.DUP_X1);
                    visitInsn(Opcodes.SWAP);
                    visitInsn(Opcodes.ICONST_0);
                    visitInsn(Opcodes.SWAP);
                    visitInsn(Opcodes.AASTORE);
                    for (int arg = 0; arg < 2; arg++) {
                        visitInsn(Opcodes.DUP);
                        visitLdcInsn(arg + 1);
                        visitVarInsn(Opcodes.ALOAD, arg);
                        visitInsn(Opcodes.AASTORE);
                    }
                    invokeBridge(this, "legacy", false);
                    visitTypeInsn(Opcodes.CHECKCAST, "java/util/Map");
                }
                super.visitInsn(opcode);
            }
        };
    }

    private static MethodVisitor unpackTextures(MethodVisitor original) {
        return new MethodVisitor(Opcodes.ASM9, original) {
            @Override
            public void visitCode() {
                super.visitCode();
                visitInsn(Opcodes.ICONST_3);
                visitTypeInsn(Opcodes.ANEWARRAY, "java/lang/Object");
                for (int arg = 0; arg < 2; arg++) {
                    visitInsn(Opcodes.DUP);
                    visitInsn(Opcodes.ICONST_0 + arg);
                    visitVarInsn(Opcodes.ALOAD, arg);
                    visitInsn(Opcodes.AASTORE);
                }
                storeResultType(this, TEXTURES);
                invokeBridge(this, "unpack", true);
                visitInsn(Opcodes.DUP);
                Label originalPath = new Label();
                visitJumpInsn(Opcodes.IFNULL, originalPath);
                visitTypeInsn(Opcodes.CHECKCAST, TEXTURES);
                visitInsn(Opcodes.ARETURN);
                visitLabel(originalPath);
                visitFrame(Opcodes.F_SAME1, 0, null, 1, new Object[]{"java/lang/Object"});
                visitInsn(Opcodes.POP);
            }
        };
    }

    private static void storeResultType(MethodVisitor visitor, String type) {
        visitor.visitInsn(Opcodes.DUP);
        visitor.visitInsn(Opcodes.ICONST_2);
        visitor.visitLdcInsn(Type.getObjectType(type));
        visitor.visitInsn(Opcodes.AASTORE);
    }

    private static void invokeBridge(MethodVisitor visitor, String method, boolean typedResult) {
        // Resolve the bridge explicitly through bootstrap, even when a mod loader filters its package.
        visitor.visitLdcInsn(BRIDGE);
        visitor.visitInsn(Opcodes.ICONST_0);
        visitor.visitInsn(Opcodes.ACONST_NULL);
        visitor.visitMethodInsn(Opcodes.INVOKESTATIC, "java/lang/Class", "forName",
                "(Ljava/lang/String;ZLjava/lang/ClassLoader;)Ljava/lang/Class;", false);
        visitor.visitLdcInsn(method);
        visitor.visitInsn(Opcodes.ICONST_3);
        visitor.visitTypeInsn(Opcodes.ANEWARRAY, "java/lang/Class");
        for (int arg = 0; arg < 3; arg++) {
            visitor.visitInsn(Opcodes.DUP);
            visitor.visitInsn(Opcodes.ICONST_0 + arg);
            visitor.visitLdcInsn(Type.getObjectType(arg == 2 && typedResult ? "java/lang/Class" : "java/lang/Object"));
            visitor.visitInsn(Opcodes.AASTORE);
        }
        visitor.visitMethodInsn(Opcodes.INVOKEVIRTUAL, "java/lang/Class", "getMethod",
                "(Ljava/lang/String;[Ljava/lang/Class;)Ljava/lang/reflect/Method;", false);
        visitor.visitInsn(Opcodes.SWAP);
        visitor.visitInsn(Opcodes.ACONST_NULL);
        visitor.visitInsn(Opcodes.SWAP);
        visitor.visitMethodInsn(Opcodes.INVOKEVIRTUAL, "java/lang/reflect/Method", "invoke",
                "(Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;", false);
    }
}
