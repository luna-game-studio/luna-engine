// Fixing invalid scales: Shape::ScaleShape on shapes whose scale would shear or deform a child.
#include <Jolt/Jolt.h>
#include <Jolt/RegisterTypes.h>
#include <Jolt/Core/Factory.h>
#include <Jolt/Physics/Collision/Shape/BoxShape.h>
#include <Jolt/Physics/Collision/Shape/SphereShape.h>
#include <Jolt/Physics/Collision/Shape/ScaledShape.h>
#include <Jolt/Physics/Collision/Shape/RotatedTranslatedShape.h>
#include <Jolt/Physics/Collision/Shape/StaticCompoundShape.h>
#include <cstdio>
using namespace JPH;
static void dump(const char *name, const Shape *s) {
	Vec3 c = s->GetCenterOfMass();
	printf("%s: subtype %d com (%.9g %.9g %.9g)\n", name, (int)s->GetSubType(), c.GetX(), c.GetY(), c.GetZ());
	const Shape *top = s;
	if (s->GetSubType() == EShapeSubType::Scaled) {
		Vec3 sc = static_cast<const ScaledShape *>(s)->GetScale();
		printf("  scaled (%.9g %.9g %.9g)\n", sc.GetX(), sc.GetY(), sc.GetZ());
	}
	if (s->GetSubType() == EShapeSubType::RotatedTranslated) {
		const RotatedTranslatedShape *rt = static_cast<const RotatedTranslatedShape *>(s);
		Vec3 p = rt->GetPosition(); Quat q = rt->GetRotation();
		printf("  rotated translated pos (%.9g %.9g %.9g) rot (%.9g %.9g %.9g %.9g)\n", p.GetX(), p.GetY(), p.GetZ(), q.GetX(), q.GetY(), q.GetZ(), q.GetW());
		dump("  inner", rt->GetInnerShape());
	}
	if (top->GetSubType() != EShapeSubType::StaticCompound) return;
	const StaticCompoundShape *cs = static_cast<const StaticCompoundShape *>(top);
	for (const CompoundShape::SubShape &ss : cs->GetSubShapes()) {
		Vec3 p = ss.GetPositionCOM(); Quat q = ss.GetRotation();
		const Shape *leaf = ss.mShape;
		Vec3 scale = Vec3::sOne();
		if (leaf->GetSubType() == EShapeSubType::Scaled) { scale = static_cast<const ScaledShape *>(leaf)->GetScale(); leaf = static_cast<const ScaledShape *>(leaf)->GetInnerShape(); }
		printf("  child subtype %d pos_com (%.9g %.9g %.9g) rot (%.9g %.9g %.9g %.9g) scale (%.9g %.9g %.9g)\n", (int)leaf->GetSubType(), p.GetX(), p.GetY(), p.GetZ(), q.GetX(), q.GetY(), q.GetZ(), q.GetW(), scale.GetX(), scale.GetY(), scale.GetZ());
	}
}
int main() {
	RegisterDefaultAllocator();
	Factory::sInstance = new Factory();
	RegisterTypes();
	// A non-uniformly scaled sphere becomes a uniformly scaled one.
	Ref<Shape> sphere = new SphereShape(1.0f);
	Ref<Shape> stretched = new ScaledShape(sphere, Vec3(2, 1, 1));
	printf("stretched sphere valid %d\n", stretched->IsValidScale(Vec3::sOne()));
	dump("stretched sphere fixed", stretched->ScaleShape(Vec3::sOne()).Get());
	// A non-uniform scale around a rotated box shears it.
	Ref<Shape> rotated = new RotatedTranslatedShape(Vec3::sZero(), Quat::sRotation(Vec3::sAxisZ(), 0.7f), new BoxShape(Vec3::sOne(), 0.05f));
	Ref<Shape> sheared = new ScaledShape(rotated, Vec3(2, 1, 1));
	printf("sheared box valid %d\n", sheared->IsValidScale(Vec3::sOne()));
	dump("sheared box fixed", sheared->ScaleShape(Vec3::sOne()).Get());
	// A compound with a rotated box and an offset sphere, scaled non-uniformly and mirrored.
	StaticCompoundShapeSettings cs;
	cs.AddShape(Vec3(1, 2, 3), Quat::sRotation(Vec3::sAxisX(), 0.3f), new BoxShape(Vec3(0.5f, 1, 1.5f)));
	cs.AddShape(Vec3(-2, 0, 1), Quat::sIdentity(), sphere);
	Ref<Shape> compound = cs.Create().Get();
	dump("compound scaled (1,3,-2)", compound->ScaleShape(Vec3(1, 3, -2)).Get());
	// Valid scales only wrap the shape.
	Ref<Shape> box = new BoxShape(Vec3::sOne());
	dump("box scaled (1,2,3)", box->ScaleShape(Vec3(1, 2, 3)).Get());
	printf("box unit scale same %d\n", box->ScaleShape(Vec3::sOne()).Get() == box);
	printf("zero scale error: %s\n", sphere->ScaleShape(Vec3::sZero()).GetError().c_str());
	return 0;
}
